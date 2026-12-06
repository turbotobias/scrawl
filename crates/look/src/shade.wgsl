// The look's shading: one source for every renderer that draws a world. PaceMap includes it as
// WGSL; Scrawl Studio's Metal kernel gets it translated at build time (naga). Pure functions of
// numbers: no textures and no bindings, so each engine keeps its own way of fetching texels.
// Every name starts with `look_`, so it can sit beside any engine's own.

const LOOK_PI: f32 = 3.14159265;
const LOOK_TAU: f32 = 6.28318531;

fn look_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// A direction as a sky turned `a` radians about the vertical sees it: turn a world direction
// with this before looking it up in the sky (`look_equirect_uv`) or its light (`look_ambient`).
fn look_turn(d: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(d.x * c - d.z * s, d.y, d.z * c + d.x * s);
}

// Where direction `d` falls in an equirectangular picture: u around from -z toward +x (0.5 is
// -z), v down from straight up. The bake (`look::bake::direction`) is its inverse.
fn look_equirect_uv(d: vec3<f32>) -> vec2<f32> {
    let u = fract(atan2(d.x, -d.z) / LOOK_TAU + 0.5);
    let v = acos(clamp(d.y, -1.0, 1.0)) / LOOK_PI;
    return vec2<f32>(u, v);
}

// The mip level of an equirectangular sky `width` texels wide whose blur matches a GGX lobe of
// roughness `rough`.
fn look_sky_lod(rough: f32, width: f32) -> f32 {
    let lobe = max(rough * rough, 0.002) * 1.6;
    return max(0.0, log2(lobe * width / LOOK_TAU));
}

// The sky's light on a surface facing `n` (already turned), over π: the nine coefficients of
// `look::bake::Light::sh`, weighed as `look::bake::basis` weighs them.
fn look_ambient(
    n: vec3<f32>,
    c0: vec3<f32>, c1: vec3<f32>, c2: vec3<f32>, c3: vec3<f32>, c4: vec3<f32>,
    c5: vec3<f32>, c6: vec3<f32>, c7: vec3<f32>, c8: vec3<f32>,
) -> vec3<f32> {
    let e = c0 * 0.282095
        + c1 * (0.488603 * n.y)
        + c2 * (0.488603 * n.z)
        + c3 * (0.488603 * n.x)
        + c4 * (1.092548 * n.x * n.y)
        + c5 * (1.092548 * n.y * n.z)
        + c6 * (0.315392 * (3.0 * n.z * n.z - 1.0))
        + c7 * (1.092548 * n.x * n.z)
        + c8 * (0.546274 * (n.x * n.x - n.y * n.y));
    return max(e, vec3<f32>(0.0));
}

// MARK: the surface's response (GGX microfacets, Smith shadowing, Schlick's Fresnel)

fn look_ggx(noh: f32, a: f32) -> f32 {
    let a2 = a * a;
    let d = noh * noh * (a2 - 1.0) + 1.0;
    return a2 / (LOOK_PI * d * d);
}

fn look_smith(nov: f32, nol: f32, rough: f32) -> f32 {
    let k = (rough + 1.0) * (rough + 1.0) / 8.0;
    return (nov / (nov * (1.0 - k) + k)) * (nol / (nol * (1.0 - k) + k));
}

fn look_schlick(c: f32, f0: vec3<f32>) -> vec3<f32> {
    return f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - c, 5.0);
}

// One directional light of `color` (over π) from `l` on a surface: diffuse plus a GGX highlight.
fn look_direct(
    n: vec3<f32>, v: vec3<f32>, l: vec3<f32>, color: vec3<f32>,
    diffuse: vec3<f32>, f0: vec3<f32>, rough: f32,
) -> vec3<f32> {
    let nol = dot(n, l);
    if (nol <= 0.0) {
        return vec3<f32>(0.0);
    }
    let nov = max(dot(n, v), 1e-3);
    let h = normalize(l + v);
    let a = max(rough * rough, 0.0025);
    let f = look_schlick(max(0.0, dot(h, v)), f0);
    let spec = look_ggx(max(0.0, dot(n, h)), a) * look_smith(nov, nol, rough) * f / (4.0 * nov * nol + 1e-4);
    return color * nol * (diffuse * (vec3<f32>(1.0) - f) + spec * LOOK_PI);
}

// How much of the surroundings a surface reflects, over the whole of its highlight's lobe
// (Karis's fit to the split-sum integral): multiply what the sky shows at `look_sky_lod`.
fn look_reflectance(f0: vec3<f32>, rough: f32, nov: f32) -> vec3<f32> {
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = rough * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * nov)) * r.x + r.y;
    let ab = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    return f0 * ab.x + vec3<f32>(ab.y);
}

// A normal map's texel `t` (0..1, OpenGL convention: green up) on a surface whose map runs along
// `tx` (right) and `ty` (up) over normal `n`; `strength` 0 flattens it, 1 is as scanned.
fn look_normal_map(t: vec3<f32>, tx: vec3<f32>, ty: vec3<f32>, n: vec3<f32>, strength: f32) -> vec3<f32> {
    let m = t * 2.0 - vec3<f32>(1.0);
    return normalize(tx * (m.x * strength) + ty * (m.y * strength) + n * max(m.z, 1e-3));
}

// MARK: the sky's own ground

// Where to look in a sky taken `height` metres up for its ground at floor point `p` (metres, the
// place's foot at the origin), seen along `rd`: the photograph's ground lies on the floor out to
// `reach` metres and becomes a far dome beyond. `reach` 0: the sky has no ground, look along `rd`.
fn look_ground_dir(p: vec3<f32>, rd: vec3<f32>, height: f32, reach: f32) -> vec3<f32> {
    if (reach <= 0.0) {
        return rd;
    }
    let near = normalize(p - vec3<f32>(0.0, height, 0.0));
    let far = smoothstep(reach * 0.6, reach, length(p.xz));
    return normalize(mix(near, rd, far));
}

// MARK: the tone curve, scene light to the picture's

// Khronos PBR Neutral: colours kept as they are up to 0.76, highlights rolled off toward white
// with their hue. The default, so a screen's picture keeps its colours.
fn look_tone_neutral(color: vec3<f32>) -> vec3<f32> {
    let start = 0.76;
    let desaturation = 0.15;
    let x = min(color.r, min(color.g, color.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    var c = color - vec3<f32>(offset);
    let peak = max(c.r, max(c.g, c.b));
    if (peak < start) {
        return c;
    }
    let d = 1.0 - start;
    let rolled = 1.0 - d * d / (peak + d - start);
    c = c * (rolled / peak);
    let g = 1.0 - 1.0 / (desaturation * (peak - rolled) + 1.0);
    return mix(c, vec3<f32>(rolled), g);
}

fn look_agx_curve(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x + 0.4298 * x2 + 0.1191 * x - vec3<f32>(0.00232);
}

// AgX (Troy Sobotka's, in Benjamin Wrensch's fit): film-like, bright colours fade to white the
// way film's do. Returns linear light.
fn look_tone_agx(color: vec3<f32>) -> vec3<f32> {
    let inset = mat3x3<f32>(
        vec3<f32>(0.842479062253094, 0.0423282422610123, 0.0423756549057051),
        vec3<f32>(0.0784335999999992, 0.878468636469772, 0.0784336),
        vec3<f32>(0.0792237451477643, 0.0791661274605434, 0.879142973793104),
    );
    let outset = mat3x3<f32>(
        vec3<f32>(1.19687900512017, -0.0528968517574562, -0.0529716355144438),
        vec3<f32>(-0.0980208811401368, 1.15190312990417, -0.0980434501171241),
        vec3<f32>(-0.0990297440797205, -0.0989611768448433, 1.15107367264116),
    );
    let lo = -12.47393;
    let hi = 4.026069;
    var v = inset * max(color, vec3<f32>(1e-10));
    v = clamp(log2(v), vec3<f32>(lo), vec3<f32>(hi));
    v = (v - vec3<f32>(lo)) / (hi - lo);
    v = outset * look_agx_curve(v);
    return pow(max(v, vec3<f32>(0.0)), vec3<f32>(2.2));
}

// The tone curve by number: 0 neutral, 1 film (AgX).
fn look_tone(color: vec3<f32>, curve: f32) -> vec3<f32> {
    if (curve > 0.5) {
        return look_tone_agx(color);
    }
    return look_tone_neutral(color);
}
