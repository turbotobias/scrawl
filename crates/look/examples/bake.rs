//! Bakes skies and prints what was measured: `cargo run --release -p look --example bake -- <sky.exr|.hdr>…`

fn main() {
    for path in std::env::args().skip(1) {
        let started = std::time::Instant::now();
        match look::bake::read(std::path::Path::new(&path)) {
            Ok(sky) => {
                let light = look::bake::bake(&sky);
                let s = light.sun;
                let el = s.dir[1].asin().to_degrees();
                let az = s.dir[0].atan2(-s.dir[2]).to_degrees();
                let sun = look::bake::luma(s.color) * s.dir[1].max(0.0);
                println!(
                    "{path}\n  sun {el:.0}° up, {az:.0}° round, spread {:.1}°, {:.0}% of the light on the floor · scale {:.3e} · horizon {:.2} · {:.0} ms",
                    s.spread.to_degrees(),
                    100.0 * sun / look::bake::TARGET,
                    light.scale,
                    look::bake::luma(light.horizon),
                    started.elapsed().as_secs_f64() * 1000.0
                );
            }
            Err(e) => eprintln!("{e}"),
        }
    }
}
