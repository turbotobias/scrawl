import CoreImage
import CoreImage.CIFilterBuiltins
import Foundation
import Metal
import MetalKit
import simd

// Studio's environment: the picture (the camera's view of the recording, with the ink and the
// pointer) on the screen of a device standing in a lit 3D scene.
//
// Rust (src/studio/environment.rs) decides the scene: the device as rounded boxes, the screen on
// one of them, the lights, the world, the particles and a camera key every 1/30 s. This renders
// it: the picture into a mipmapped texture, then one Metal compute pass that ray-traces the boxes
// (signed distances inside each box's bounds) and the floor plane, with soft shadows, ambient
// occlusion, a floor that reflects, the screen's light on what's near it, a grid, fog and
// particles; a few samples a pixel. Core Image finishes it: depth of field from the pass's
// blur mask, bloom, vignette and grain. Everything is linear light until the output.

extension ExportPlan {
  struct Environment: Decodable {
    var picture: [Int]
    var parts: [Part]
    var screen: Screen
    /// `[t, eye x y z, target x y z, vertical fov°]`, t on the video clock (ms).
    var keys: [[Double]]
    var light: Light
    var world: World
    var particles: Particles
    var finish: Finish

    struct Part: Decodable {
      var center: [Float]
      /// Its x, y and z directions.
      var axes: [[Float]]
      var half: [Float]
      var radius: Float
      var bevel: Float
      var color: [Float]
      var rough: Float
      var metal: Float
      /// Casts shadows and darkens what is near it.
      var casts: Bool?
      /// A clear coat (glass) over the colour, 0–1.
      var coat: Float?
    }
    struct Screen: Decodable {
      var part: Int
      var center: [Float]
      var x: [Float]
      var y: [Float]
      var half: [Float]
      var radius: Float
      var gloss: Float
      /// A phone's Dynamic Island: centre x, y, half width, half height (along the screen's x
      /// and y, world units) and corner radius.
      var island: [Float]?
    }
    struct Light: Decodable {
      var key: [Float], keyColor: [Float]
      var fill: [Float], fillColor: [Float]
      var rim: [Float], rimColor: [Float]
      var sky: [Float], ground: [Float]
      var glow: Float
      var softness: Float
    }
    struct World: Decodable {
      var top: [Float], bottom: [Float]
      var floor: [Float]?
      var reflect: Float
      var rough: Float
      var grid: Float
      var gridColor: [Float]
      var fog: Float
      /// 0 plain, 1 concrete, 2 wood, 3 tile.
      var surface: Int?
      var hills: Float?
      var sun: Float?
      /// World units in a metre.
      var metres: Float?
      /// A photographed sky (`look::bake` measured its light).
      var sky: SkyLook?
      /// A scanned surface's maps.
      var maps: Maps?
      /// How far the floor reaches before the sky's own ground, metres.
      var reach: Float?
    }
    struct SkyLook: Decodable {
      var path: String
      var scale: Float, cap: Float
      var coneDir: [Float], cone: Float
      var turn: Float
      var sh: [[Float]]
      var reach: Float, height: Float
      var blur: Float
    }
    struct Maps: Decodable {
      var base: String, normal: String, arm: String
      /// World units one repeat covers, across.
      var size: Float
      /// A repeat's height over its width (1: square); none from an older plan.
      var aspect: Float?
      var free: Bool
    }
    struct Particles: Decodable {
      var count: Int
      var color: [Float]
      var size: Float
      var center: [Float]
      var half: [Float]
    }
    struct Finish: Decodable {
      var exposure: Float
      var bloom: Float
      var vignette: Float
      var grain: Float
      var focus: Float
      /// 0 neutral, 1 film.
      var tone: Int?
    }
  }
}

/// The skies and surface maps on the GPU, loaded once per file and kept: a sky is capped near
/// its sun and scaled as its bake says (`look::bake::prepare`), so what the kernel samples is the
/// light that is left after the sun became the key.
enum LookTextures {
  private static let lock = NSLock()
  private static var kept: [String: MTLTexture] = [:]

  static func sky(_ sky: ExportPlan.Environment.SkyLook, device: MTLDevice, queue: MTLCommandQueue) -> MTLTexture? {
    let key = "\(sky.path)|\(sky.scale)|\(sky.cap)"
    return keep(key) { loadSky(sky, device: device, queue: queue) }
  }

  static func map(_ path: String, srgb: Bool, device: MTLDevice) -> MTLTexture? {
    keep("\(path)|\(srgb)") {
      let loader = MTKTextureLoader(device: device)
      return try? loader.newTexture(URL: URL(filePath: path), options: [
        .SRGB: srgb,
        .generateMipmaps: true,
        .textureStorageMode: MTLStorageMode.private.rawValue,
        .textureUsage: MTLTextureUsage([.shaderRead, .renderTarget]).rawValue,
      ])
    }
  }

  /// A 1×1 grey stand-in, for a kernel that needs something bound.
  static func blank(device: MTLDevice) -> MTLTexture? {
    keep("blank") {
      let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba8Unorm, width: 1, height: 1, mipmapped: false)
      d.usage = [.shaderRead]
      let t = device.makeTexture(descriptor: d)
      var grey: [UInt8] = [128, 128, 255, 255]
      t?.replace(region: MTLRegionMake2D(0, 0, 1, 1), mipmapLevel: 0, withBytes: &grey, bytesPerRow: 4)
      return t
    }
  }

  private static func keep(_ key: String, _ make: () -> MTLTexture?) -> MTLTexture? {
    lock.lock()
    defer { lock.unlock() }
    if let t = kept[key] { return t }
    guard let t = make() else { return nil }
    kept[key] = t
    return t
  }

  private static func loadSky(_ sky: ExportPlan.Environment.SkyLook, device: MTLDevice, queue: MTLCommandQueue) -> MTLTexture? {
    guard let image = CIImage(contentsOf: URL(filePath: sky.path)) else { return nil }
    let w = Int(image.extent.width), h = Int(image.extent.height)
    guard w > 8, h > 4 else { return nil }
    var texels = [Float](repeating: 0, count: w * h * 4)
    let context = CIContext(options: [.workingColorSpace: EnvironmentRenderer.linear, .cacheIntermediates: false])
    texels.withUnsafeMutableBytes { raw in
      context.render(image, toBitmap: raw.baseAddress!, rowBytes: w * 16, bounds: image.extent, format: .RGBAf, colorSpace: EnvironmentRenderer.linear)
    }
    // Cap near the sun, then scale (row 0 is straight up; directions as `look::bake::direction`).
    let cone = SIMD3<Float>(sky.coneDir.count == 3 ? sky.coneDir[0] : 0, sky.coneDir.count == 3 ? sky.coneDir[1] : 1, sky.coneDir.count == 3 ? sky.coneDir[2] : 0)
    var half = [Float16](repeating: 0, count: w * h * 4)
    for y in 0..<h {
      let theta = (Float(y) + 0.5) / Float(h) * .pi
      let (st, ct) = (sin(theta), cos(theta))
      for x in 0..<w {
        let phi = ((Float(x) + 0.5) / Float(w) - 0.5) * 2 * .pi
        let i = (y * w + x) * 4
        var c = SIMD3<Float>(texels[i], texels[i + 1], texels[i + 2])
        if !(c.x.isFinite && c.y.isFinite && c.z.isFinite) { c = .zero }
        let l = 0.2126 * c.x + 0.7152 * c.y + 0.0722 * c.z
        if l > sky.cap {
          let d = SIMD3<Float>(st * sin(phi), ct, -st * cos(phi))
          if simd_dot(d, cone) >= sky.cone { c *= sky.cap / l }
        }
        c *= sky.scale
        half[i] = Float16(min(c.x, 60000))
        half[i + 1] = Float16(min(c.y, 60000))
        half[i + 2] = Float16(min(c.z, 60000))
        half[i + 3] = 1
      }
    }
    let d = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba16Float, width: w, height: h, mipmapped: true)
    d.usage = [.shaderRead, .renderTarget]
    d.storageMode = .shared
    guard let texture = device.makeTexture(descriptor: d) else { return nil }
    half.withUnsafeBytes { raw in
      texture.replace(region: MTLRegionMake2D(0, 0, w, h), mipmapLevel: 0, withBytes: raw.baseAddress!, bytesPerRow: w * 8)
    }
    if let commands = queue.makeCommandBuffer(), let blit = commands.makeBlitCommandEncoder() {
      blit.generateMipmaps(for: texture)
      blit.endEncoding()
      commands.commit()
      commands.waitUntilCompleted()
    }
    return texture
  }
}

/// Renders one environment frame around a picture. Safe to call from several threads (the
/// preview's compositor): the GPU work is one at a time, and each frame gets its own output.
final class EnvironmentRenderer: @unchecked Sendable {
  let scene: ExportPlan.Environment
  let width: Int, height: Int
  let pictureW: Int, pictureH: Int
  let samples: Int
  private let gpu: EnvironmentGPU
  private let lock = NSLock()
  private var pictureTexture: MTLTexture?
  static let linear = CGColorSpace(name: CGColorSpace.extendedLinearSRGB)!

  init?(scene: ExportPlan.Environment, width: Int, height: Int, pictureW: Int, pictureH: Int, samples: Int) {
    guard let gpu = EnvironmentGPU.shared else { return nil }
    self.scene = scene
    self.gpu = gpu
    self.width = max(2, width)
    self.height = max(2, height)
    self.pictureW = max(2, pictureW)
    self.pictureH = max(2, pictureH)
    self.samples = samples
  }

  /// The camera key at `ms`, between keys.
  func camera(at ms: Double) -> (eye: SIMD3<Float>, target: SIMD3<Float>, fov: Float) {
    let keys = scene.keys
    func at(_ k: [Double]) -> (SIMD3<Float>, SIMD3<Float>, Float) {
      (SIMD3(Float(k[1]), Float(k[2]), Float(k[3])), SIMD3(Float(k[4]), Float(k[5]), Float(k[6])), Float(k[7]))
    }
    guard let first = keys.first, first.count >= 8 else {
      return (SIMD3(0, 0.6, 4), SIMD3(0, 0.6, 0), 28)
    }
    if ms <= first[0] { return at(first) }
    var lo = 0, hi = keys.count - 1
    if ms >= keys[hi][0] { return at(keys[hi]) }
    while lo < hi - 1 {
      let mid = (lo + hi) / 2
      if keys[mid][0] <= ms { lo = mid } else { hi = mid }
    }
    let (a, b) = (at(keys[lo]), at(keys[hi]))
    let f = Float((ms - keys[lo][0]) / max(1e-6, keys[hi][0] - keys[lo][0]))
    return (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f, a.2 + (b.2 - a.2) * f)
  }

  /// The finished frame (Core Image, y up, `width` × `height`), or nil when the GPU fails.
  func render(picture: CIImage, ms: Double) -> CIImage? {
    let pixelFormat = MTLPixelFormat.rgba16Float
    let outDescriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: pixelFormat, width: width, height: height, mipmapped: false)
    outDescriptor.usage = [.shaderWrite, .shaderRead]
    outDescriptor.storageMode = .private
    guard let color = gpu.device.makeTexture(descriptor: outDescriptor),
          let blur = gpu.device.makeTexture(descriptor: outDescriptor)
    else { return nil }

    lock.lock()
    defer { lock.unlock() }
    if pictureTexture == nil {
      let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: pixelFormat, width: pictureW, height: pictureH, mipmapped: true)
      descriptor.usage = [.shaderRead, .shaderWrite, .renderTarget]
      descriptor.storageMode = .private
      pictureTexture = gpu.device.makeTexture(descriptor: descriptor)
    }
    guard let texture = pictureTexture, let commands = gpu.queue.makeCommandBuffer() else { return nil }

    // The picture, top row first (Metal's texture origin is the top left).
    let destination = CIRenderDestination(mtlTexture: texture, commandBuffer: commands)
    destination.colorSpace = Self.linear
    destination.isFlipped = true
    let fitted = picture
      .transformed(by: CGAffineTransform(translationX: -picture.extent.minX, y: -picture.extent.minY))
      .transformed(by: CGAffineTransform(scaleX: Double(pictureW) / max(1, picture.extent.width), y: Double(pictureH) / max(1, picture.extent.height)))
    guard (try? gpu.ci.startTask(toRender: fitted, from: CGRect(x: 0, y: 0, width: pictureW, height: pictureH), to: destination, at: .zero)) != nil else { return nil }
    if texture.mipmapLevelCount > 1, let blit = commands.makeBlitCommandEncoder() {
      blit.generateMipmaps(for: texture)
      blit.endEncoding()
    }

    var uniforms = self.uniforms(ms: ms, levels: texture.mipmapLevelCount)
    guard let encoder = commands.makeComputeCommandEncoder() else { return nil }
    encoder.setComputePipelineState(gpu.pipeline)
    encoder.setTexture(texture, index: 0)
    encoder.setTexture(color, index: 1)
    encoder.setTexture(blur, index: 2)
    let blank = LookTextures.blank(device: gpu.device)
    let world = scene.world
    let skyTexture = world.sky.flatMap { LookTextures.sky($0, device: gpu.device, queue: gpu.queue) }
    let maps = world.maps.flatMap { m -> [MTLTexture]? in
      guard let b = LookTextures.map(m.base, srgb: true, device: gpu.device),
            let n = LookTextures.map(m.normal, srgb: false, device: gpu.device),
            let a = LookTextures.map(m.arm, srgb: false, device: gpu.device) else { return nil }
      return [b, n, a]
    }
    encoder.setTexture(skyTexture ?? blank, index: 3)
    encoder.setTexture(maps?[0] ?? blank, index: 4)
    encoder.setTexture(maps?[1] ?? blank, index: 5)
    encoder.setTexture(maps?[2] ?? blank, index: 6)
    uniforms[35] = SIMD4(skyTexture == nil ? 0 : 1, uniforms[35].y, uniforms[35].z, Float(skyTexture?.width ?? 1))
    uniforms[36] = SIMD4(maps == nil ? 0 : 1, uniforms[36].y, uniforms[36].z, Float(maps?[0].width ?? 1))
    encoder.setBytes(&uniforms, length: uniforms.count * MemoryLayout<SIMD4<Float>>.stride, index: 0)
    let group = MTLSize(width: 8, height: 8, depth: 1)
    encoder.dispatchThreadgroups(MTLSize(width: (width + 7) / 8, height: (height + 7) / 8, depth: 1), threadsPerThreadgroup: group)
    encoder.endEncoding()
    commands.commit()
    commands.waitUntilCompleted()
    guard commands.status == .completed else { return nil }

    // Row 0 of the pass's textures is the bottom of the frame, as Core Image has it.
    guard var image = CIImage(mtlTexture: color, options: [.colorSpace: Self.linear]) else { return nil }
    let rect = CGRect(x: 0, y: 0, width: width, height: height)
    let short = Double(min(width, height))
    let finish = scene.finish
    if finish.focus > 0.01, let mask = CIImage(mtlTexture: blur, options: [.colorSpace: Self.linear]) {
      image = image.clampedToExtent().applyingFilter("CIMaskedVariableBlur", parameters: [
        "inputMask": mask.clampedToExtent(),
        kCIInputRadiusKey: Double(finish.focus) * short * 0.016,
      ]).cropped(to: rect)
    }
    if finish.bloom > 0.01 {
      let k = Double(finish.bloom) * 2.2
      let bright = image
        .applyingFilter("CIColorMatrix", parameters: ["inputBiasVector": CIVector(x: -0.72, y: -0.72, z: -0.72, w: 0)])
        .applyingFilter("CIColorClamp", parameters: [
          "inputMinComponents": CIVector(x: 0, y: 0, z: 0, w: 0),
          "inputMaxComponents": CIVector(x: 4, y: 4, z: 4, w: 0),
        ])
        .applyingFilter("CIColorMatrix", parameters: [
          "inputRVector": CIVector(x: k, y: 0, z: 0, w: 0),
          "inputGVector": CIVector(x: 0, y: k, z: 0, w: 0),
          "inputBVector": CIVector(x: 0, y: 0, z: k, w: 0),
          "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 0),
        ])
      let wide = bright.clampedToExtent().applyingGaussianBlur(sigma: short * 0.03).cropped(to: rect)
      let near = bright.clampedToExtent().applyingGaussianBlur(sigma: short * 0.008).cropped(to: rect)
      image = wide.applyingFilter("CIAdditionCompositing", parameters: [kCIInputBackgroundImageKey: image])
      image = near.applyingFilter("CIAdditionCompositing", parameters: [kCIInputBackgroundImageKey: image])
    }
    if finish.vignette > 0.01 {
      image = image.applyingFilter("CIVignetteEffect", parameters: [
        kCIInputCenterKey: CIVector(x: Double(width) / 2, y: Double(height) / 2),
        kCIInputRadiusKey: hypot(Double(width), Double(height)) * 0.42,
        kCIInputIntensityKey: Double(finish.vignette) * 0.9,
        "inputFalloff": 0.55,
      ]).cropped(to: rect)
    }
    if finish.grain > 0.01, let noise = EnvironmentGPU.noise {
      // A new patch of noise each frame, multiplying the light by 1 ± a: grain in the mid-tones
      // and the highlights, none in the blacks.
      let frame = (ms / (1000.0 / 30.0)).rounded()
      let a = Double(finish.grain) * 0.14
      let grain = noise
        .transformed(by: CGAffineTransform(translationX: -(frame * 211).truncatingRemainder(dividingBy: 4096).rounded(), y: -(frame * 97).truncatingRemainder(dividingBy: 4096).rounded()))
        .cropped(to: rect)
        .applyingFilter("CIColorMatrix", parameters: [
          "inputRVector": CIVector(x: 2 * a, y: 0, z: 0, w: 0),
          "inputGVector": CIVector(x: 2 * a, y: 0, z: 0, w: 0),
          "inputBVector": CIVector(x: 2 * a, y: 0, z: 0, w: 0),
          "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 0),
          "inputBiasVector": CIVector(x: 1 - a, y: 1 - a, z: 1 - a, w: 1),
        ])
      image = grain.applyingFilter("CIMultiplyCompositing", parameters: [kCIInputBackgroundImageKey: image]).cropped(to: rect)
    }
    return image.cropped(to: rect)
  }

  // The layout `environmentShader` reads: float4s, then six for each part from `partsAt`.
  static let partsAt = 48
  static let maxParts = 16

  private func uniforms(ms: Double, levels: Int) -> [SIMD4<Float>] {
    let s = scene
    func v(_ a: [Float]) -> SIMD3<Float> { SIMD3(a.count > 0 ? a[0] : 0, a.count > 1 ? a[1] : 0, a.count > 2 ? a[2] : 0) }
    func f4(_ a: SIMD3<Float>, _ w: Float) -> SIMD4<Float> { SIMD4(a.x, a.y, a.z, w) }
    let cam = camera(at: ms)
    let forward = simd_normalize(cam.target - cam.eye)
    var right = simd_cross(forward, SIMD3(0, 1, 0))
    if simd_length(right) < 1e-4 { right = SIMD3(1, 0, 0) }
    right = simd_normalize(right)
    let up = simd_cross(right, forward)
    let tanHalf = tan(cam.fov.clamped(8, 100) / 2 * .pi / 180)
    let sx = v(s.screen.x), sy = v(s.screen.y)
    let normal = simd_normalize(simd_cross(sx, sy))
    let parts = s.parts.prefix(Self.maxParts)
    var u = [SIMD4<Float>](repeating: .zero, count: Self.partsAt + parts.count * 6)
    u[0] = f4(cam.eye, tanHalf)
    u[1] = f4(forward, Float(width) / Float(height))
    u[2] = f4(right, Float(width))
    u[3] = f4(up, Float(height))
    u[4] = f4(simd_normalize(v(s.light.key)), s.light.softness)
    u[5] = f4(v(s.light.keyColor), s.light.glow)
    u[6] = f4(simd_normalize(v(s.light.fill)), Float(parts.count))
    u[7] = f4(v(s.light.fillColor), Float(samples))
    u[8] = f4(simd_normalize(v(s.light.rim)), Float(ms / 1000))
    u[9] = f4(v(s.light.rimColor), s.finish.exposure)
    u[10] = f4(v(s.light.sky), simd_length(cam.target - cam.eye))
    u[11] = f4(v(s.light.ground), Float(max(0, levels - 1)))
    u[12] = f4(v(s.world.top), s.world.fog)
    u[13] = f4(v(s.world.bottom), s.world.floor == nil ? 0 : 1)
    u[14] = f4(v(s.world.floor ?? s.world.bottom), s.world.reflect)
    u[15] = f4(v(s.world.gridColor), s.world.grid)
    u[16] = f4(v(s.screen.center), s.screen.radius)
    u[17] = f4(sx, s.screen.half.first ?? 0.8)
    u[18] = f4(sy, s.screen.half.count > 1 ? s.screen.half[1] : 0.5)
    u[19] = f4(normal, s.screen.gloss)
    u[20] = f4(v(s.particles.color), Float(min(400, s.particles.count)))
    u[21] = f4(v(s.particles.center), s.particles.size)
    u[22] = f4(v(s.particles.half), s.world.rough)
    u[23] = SIMD4(Float(s.screen.part), Float(pictureW), Float(pictureH), Float(s.world.surface ?? 0))
    if let island = s.screen.island, island.count >= 5 {
      u[24] = SIMD4(island[0], island[1], island[2], island[3])
      u[25].x = island[4]
    }
    u[25].y = s.world.hills ?? 0
    u[25].z = s.world.sun ?? 0
    u[25].w = max(0.1, s.world.metres ?? 5)
    // The photographed sky's light and placing, a scanned floor's size, the tone curve. Whether
    // each is drawn (x) is settled once its texture is loaded (`render`).
    if let sky = s.world.sky {
      for k in 0..<9 where k < sky.sh.count { u[26 + k] = f4(v(sky.sh[k]), 0) }
      u[35] = SIMD4(0, sky.turn, sky.blur, 1)
      u[37].x = sky.reach
      u[37].y = sky.height
    }
    if let maps = s.world.maps {
      u[36] = SIMD4(0, max(1e-3, maps.size), maps.free ? 1 : 0, 1)
      u[38].y = max(0.05, maps.aspect ?? 1)
    }
    u[37].z = max(0.1, s.world.reach ?? 4)
    u[37].w = 1
    u[38].x = Float(s.finish.tone ?? 0)
    for (i, part) in parts.enumerated() {
      let b = Self.partsAt + i * 6
      let axes = part.axes.count == 3 ? part.axes : [[1, 0, 0], [0, 1, 0], [0, 0, 1]]
      u[b] = f4(v(part.center), part.radius)
      u[b + 1] = f4(v(axes[0]), part.bevel)
      u[b + 2] = f4(v(axes[1]), part.rough)
      u[b + 3] = f4(v(axes[2]), part.metal)
      u[b + 4] = f4(v(part.half), (part.casts ?? true) ? 1 : 0)
      u[b + 5] = f4(v(part.color), part.coat ?? 0)
    }
    return u
  }
}

private extension Float {
  func clamped(_ lo: Float, _ hi: Float) -> Float { Swift.min(hi, Swift.max(lo, self)) }
}

/// The device, queue, Core Image context and compiled pass, made once per process.
final class EnvironmentGPU: @unchecked Sendable {
  let device: MTLDevice
  let queue: MTLCommandQueue
  let pipeline: MTLComputePipelineState
  let ci: CIContext

  /// Grey noise, 0–1, tiled without end (Core Image's own generator gives stray bright pixels).
  static let noise: CIImage? = {
    let side = 256
    var generator = SystemRandomNumberGenerator()
    var bytes = [UInt8](repeating: 255, count: side * side * 4)
    for i in 0..<(side * side) {
      let v = UInt8.random(in: 0...255, using: &generator)
      bytes[i * 4] = v
      bytes[i * 4 + 1] = v
      bytes[i * 4 + 2] = v
    }
    let tile = CIImage(bitmapData: Data(bytes), bytesPerRow: side * 4, size: CGSize(width: side, height: side), format: .RGBA8, colorSpace: nil)
    let tiled = CIFilter.affineTile()
    tiled.inputImage = tile
    tiled.transform = .identity
    return tiled.outputImage
  }()

  static let shared: EnvironmentGPU? = {
    do {
      return try EnvironmentGPU()
    } catch {
      FileHandle.standardError.write(Data("environment: \(error)\n".utf8))
      return nil
    }
  }()

  private init() throws {
    guard let device = MTLCreateSystemDefaultDevice(), let queue = device.makeCommandQueue() else {
      throw HelperError("No Metal device")
    }
    let library = try device.makeLibrary(source: lookShadeMSL + environmentShader, options: nil)
    guard let function = library.makeFunction(name: "environment") else { throw HelperError("The environment pass is missing") }
    self.device = device
    self.queue = queue
    pipeline = try device.makeComputePipelineState(function: function)
    ci = CIContext(mtlCommandQueue: queue, options: [
      .cacheIntermediates: false,
      .workingColorSpace: EnvironmentRenderer.linear,
      .workingFormat: CIFormat.RGBAh,
    ])
  }
}

// The pass. World units: the screen is 1 tall, y up, the floor at y = 0 and running to the
// horizon. `u[25].w` world units make a metre, which sizes the floor's pattern and the haze.
private let environmentShader = """
#include <metal_stdlib>
using namespace metal;

constant int PARTS = 48;
constant float FAR = 400.0;
constant float PI = 3.14159265;

// The textures the kernel reads: the picture on the screen, a photographed sky (equirectangular,
// already capped and scaled) and a scanned floor's maps; 1×1 stand-ins when there are none.
struct Tex {
  texture2d<float> pic;
  texture2d<float> sky;
  texture2d<float> base;
  texture2d<float> nrm;
  texture2d<float> arm;
};

// MARK: a photographed sky

static bool skyOn(constant float4 *u) { return u[35].x > 0.5; }

// The photographed sky along world direction `d`, blurred to mip `lod`.
static float3 photo(constant float4 *u, Tex tx, float3 d, float lod) {
  constexpr sampler s(s_address::repeat, t_address::clamp_to_edge, filter::linear, mip_filter::linear);
  return tx.sky.sample(s, look_equirect_uv(look_turn(d, u[35].y)), level(lod)).rgb;
}

// Its light on a surface facing `n`, over π.
static float3 skyAmbient(constant float4 *u, float3 n) {
  return look_ambient(look_turn(n, u[35].y), u[26].xyz, u[27].xyz, u[28].xyz, u[29].xyz, u[30].xyz,
                      u[31].xyz, u[32].xyz, u[33].xyz, u[34].xyz);
}

struct Part { float3 c, ax, ay, az, h, col; float r, bevel, rough, metal, casts, coat; };

static Part getPart(constant float4 *u, int i) {
  int b = PARTS + i * 6;
  Part p;
  p.c = u[b].xyz; p.r = u[b].w;
  p.ax = u[b + 1].xyz; p.bevel = u[b + 1].w;
  p.ay = u[b + 2].xyz; p.rough = u[b + 2].w;
  p.az = u[b + 3].xyz; p.metal = u[b + 3].w;
  p.h = u[b + 4].xyz; p.casts = u[b + 4].w;
  p.col = u[b + 5].xyz; p.coat = u[b + 5].w;
  return p;
}

static float3 toLocal(Part p, float3 w) {
  float3 d = w - p.c;
  return float3(dot(d, p.ax), dot(d, p.ay), dot(d, p.az));
}

// A box with rounded corners in its x-y and rounded edges (`bevel`).
static float sdPart(Part p, float3 w) {
  float3 q = toLocal(p, w);
  float bevel = min(p.bevel, p.h.z * 0.95);
  float r = max(min(p.r, min(p.h.x, p.h.y)), bevel);
  float2 q2 = abs(q.xy) - (p.h.xy - r);
  float d2 = length(max(q2, 0.0)) + min(max(q2.x, q2.y), 0.0) - (r - bevel);
  float2 e = float2(d2, abs(q.z) - (p.h.z - bevel));
  return min(max(e.x, e.y), 0.0) + length(max(e, 0.0)) - bevel;
}

// The parts that shade others: the body and what holds it up.
static float sdCasters(constant float4 *u, float3 w) {
  int n = int(u[6].w);
  float d = 1e5;
  for (int i = 0; i < n; i++) {
    Part p = getPart(u, i);
    if (p.casts > 0.5) d = min(d, sdPart(p, w));
  }
  return d;
}

// Where the ray is inside the part's box grown by `pad`.
static bool slab(Part p, float3 ro, float3 rd, float pad, thread float &t0, thread float &t1) {
  float3 o = toLocal(p, ro);
  float3 d = float3(dot(rd, p.ax), dot(rd, p.ay), dot(rd, p.az));
  d = select(d, float3(1e-7), abs(d) < 1e-7);
  float3 inv = 1.0 / d;
  float3 h = p.h + pad;
  float3 a = (-h - o) * inv, b = (h - o) * inv;
  float3 lo = min(a, b), hi = max(a, b);
  t0 = max(max(lo.x, lo.y), lo.z);
  t1 = min(min(hi.x, hi.y), hi.z);
  return t1 > max(t0, 0.0);
}

static float trace(constant float4 *u, float3 ro, float3 rd, float tmax, thread int &hit) {
  int n = int(u[6].w);
  float best = tmax;
  hit = -1;
  for (int i = 0; i < n; i++) {
    Part p = getPart(u, i);
    float t0, t1;
    if (!slab(p, ro, rd, 0.004, t0, t1)) continue;
    float t = max(t0, 0.0);
    if (t >= best) continue;
    t1 = min(t1, best);
    for (int s = 0; s < 128 && t < t1; s++) {
      float d = sdPart(p, ro + rd * t);
      if (d < 0.00008 * max(1.0, t)) {
        best = t;
        hit = i;
        break;
      }
      t += d;
    }
  }
  return best;
}

static float3 partNormal(Part p, float3 w) {
  const float e = 0.00025;
  const float2 k = float2(1.0, -1.0);
  return normalize(k.xyy * sdPart(p, w + k.xyy * e) + k.yyx * sdPart(p, w + k.yyx * e) +
                   k.yxy * sdPart(p, w + k.yxy * e) + k.xxx * sdPart(p, w + k.xxx * e));
}

// Soft shadows from the sun's disc: `k` is sharper for a smaller sun.
static float softShadow(constant float4 *u, float3 ro, float3 rd, float k) {
  int n = int(u[6].w);
  float res = 1.0;
  for (int i = 0; i < n; i++) {
    Part p = getPart(u, i);
    if (p.casts < 0.5) continue;
    float t0, t1;
    if (!slab(p, ro, rd, 0.3, t0, t1)) continue;
    float t = max(t0, 0.002);
    for (int s = 0; s < 56 && t < t1; s++) {
      float h = sdPart(p, ro + rd * t);
      res = min(res, k * h / t);
      if (res < 0.002) return 0.0;
      t += clamp(h, 0.002, 0.1);
    }
  }
  res = clamp(res, 0.0, 1.0);
  return res * res * (3.0 - 2.0 * res);
}

static float occlusion(constant float4 *u, float3 p, float3 n, float scale) {
  float occ = 0.0, w = 1.0;
  for (int i = 1; i <= 5; i++) {
    float h = scale * float(i);
    occ += max(0.0, h - sdCasters(u, p + n * h)) * w;
    w *= 0.6;
  }
  return clamp(1.0 - occ / (scale * 2.2), 0.0, 1.0);
}

// MARK: noise

static float hash11(float n) { return fract(sin(n * 12.9898) * 43758.5453); }
static float hash21(float2 p) {
  p = fract(p * float2(123.34, 456.21));
  p += dot(p, p + 45.32);
  return fract(p.x * p.y);
}
static float noise1(float x) {
  float i = floor(x), f = fract(x);
  float s = f * f * (3.0 - 2.0 * f);
  return mix(hash11(i), hash11(i + 1.0), s);
}
static float fbm1(float x) {
  float v = 0.0, a = 0.5;
  for (int i = 0; i < 5; i++) { v += a * noise1(x); x = x * 2.03 + 17.1; a *= 0.5; }
  return v;
}
static float noise2(float2 p) {
  float2 i = floor(p), f = fract(p);
  float2 s = f * f * (3.0 - 2.0 * f);
  float a = hash21(i), b = hash21(i + float2(1, 0)), c = hash21(i + float2(0, 1)), d = hash21(i + float2(1, 1));
  return mix(mix(a, b, s.x), mix(c, d, s.x), s.y);
}
// fBm that fades its octaves out where a pixel covers more than a cycle of them.
static float fbm2(float2 p, float foot, int octaves) {
  float v = 0.0, a = 0.5, f = 1.0, total = 0.0;
  for (int i = 0; i < octaves; i++) {
    float keep = 1.0 - smoothstep(0.25, 1.0, foot * f);
    v += a * mix(0.5, noise2(p * f + float(i) * 7.31), keep);
    total += a;
    f *= 2.07;
    a *= 0.5;
  }
  return v / total;
}

// MARK: the sky, the haze and the hills

static float3 sunDir(constant float4 *u) { return u[4].xyz; }

// Light reaching the floor far off: what the hills and the haze are lit by.
static float3 farGround(constant float4 *u) {
  return u[14].xyz * (u[10].xyz + u[5].xyz * max(0.0, sunDir(u).y)) * 0.85;
}

// The haze the floor fades into toward the horizon: the sky at the horizon, a touch of ground.
static float3 haze(constant float4 *u) {
  return mix(u[13].xyz, farGround(u), 0.1);
}

// The sky's own light in direction `rd` (above the horizon), with the sun's glow.
static float3 skyGradient(constant float4 *u, float3 rd, bool sun) {
  float3 top = u[12].xyz, horizon = u[13].xyz;
  float y = max(rd.y, 0.0);
  float3 col = mix(horizon, top, pow(y, 0.42));
  col += horizon * 0.1 * exp(-y * 60.0);
  if (sun) {
    float amount = u[25].z;
    if (amount > 0.001) {
      float c = max(0.0, dot(rd, sunDir(u)));
      float3 light = u[5].xyz;
      col += light * amount * (0.35 * pow(c, 12.0) + 1.2 * pow(c, 300.0));
      col += light * amount * 30.0 * smoothstep(0.99988, 0.99994, c);
    }
  }
  return col;
}

// Hills on the horizon, two ranges, the nearer darker: where the ray meets them, their colour.
static bool hills(constant float4 *u, float3 rd, float pixelAngle, thread float3 &col) {
  float amount = u[25].y;
  if (amount <= 0.001 || u[13].w < 0.5 || rd.y < -0.001) return false;
  float az = atan2(rd.x, rd.z);
  float far = amount * (0.012 + 0.07 * pow(fbm1(az * 2.2 + 3.1), 1.5));
  float near = amount * (0.004 + 0.04 * pow(fbm1(az * 4.3 + 11.3), 1.7));
  float aa = max(pixelAngle, 1e-4);
  float inFar = clamp((far - rd.y) / aa + 0.5, 0.0, 1.0);
  float inNear = clamp((near - rd.y) / aa + 0.5, 0.0, 1.0);
  if (inFar <= 0.0) return false;
  float3 ground = farGround(u);
  float3 h = haze(u);
  // Their sunlit side a little brighter.
  float lit = 0.9 + 0.2 * clamp(sin(az - atan2(sunDir(u).x, sunDir(u).z)), -1.0, 1.0);
  // Far off, the air between tints them toward the sky's blue and lifts them.
  float3 tint = mix(h, u[12].xyz, 0.35);
  float3 farCol = mix(ground * lit * 0.8, tint, 0.62);
  float3 nearCol = mix(ground * lit * 0.7, tint, 0.38);
  float3 sky = skyGradient(u, rd, true);
  col = mix(mix(sky, farCol, inFar), nearCol, inNear);
  return true;
}

// The sky in direction `rd`; below the horizon in a void, a darker continuation.
static float3 sky(constant float4 *u, Tex tx, float3 rd, float pixelAngle) {
  if (skyOn(u)) return photo(u, tx, rd, u[35].z);
  if (rd.y < 0.0 && u[13].w < 0.5) {
    return mix(u[13].xyz, u[12].xyz, pow(-rd.y, 0.55)) * 0.55;
  }
  float3 col;
  if (hills(u, rd, pixelAngle, col)) return col;
  return skyGradient(u, rd, true);
}

// What a reflection sees: the sky (its glow, not the disc, which the highlight draws) and the
// lit floor fading into the haze.
static float3 surroundings(constant float4 *u, Tex tx, float3 r, float rough) {
  if (skyOn(u)) {
    float lod = look_sky_lod(rough, u[35].w);
    // A sky with a ground shows it below; one without has the floor running to its horizon.
    if (r.y >= 0.0 || u[13].w < 0.5 || u[37].x > 0.0) return photo(u, tx, r, lod);
    float3 floorLit = u[14].xyz * (skyAmbient(u, float3(0.0, 1.0, 0.0)) + u[5].xyz * max(0.0, sunDir(u).y));
    return mix(u[13].xyz, floorLit, smoothstep(0.0, 0.25, -r.y));
  }
  if (r.y >= 0.0 || u[13].w < 0.5) {
    float3 col;
    if (r.y >= 0.0 && hills(u, r, 0.01, col)) return col;
    return r.y >= 0.0 ? skyGradient(u, r, false) : mix(u[13].xyz, u[12].xyz, pow(-r.y, 0.55)) * 0.55;
  }
  float3 floorLit = u[14].xyz * (u[10].xyz + u[5].xyz * max(0.0, sunDir(u).y));
  return mix(haze(u), floorLit, smoothstep(0.0, 0.25, -r.y));
}

// MARK: the floor

static float lineMask(float d, float width, float foot) {
  float aa = max(foot, 1e-5);
  float sharp = clamp((width + 0.5 * aa - d) / aa, 0.0, 1.0);
  return mix(sharp, min(1.0, 2.0 * width / max(aa, 1e-5)), smoothstep(width, width * 8.0, aa)) ;
}

// The floor's colour and roughness at `xz` (world units) for a pixel `foot` wide.
static float3 surface(constant float4 *u, float2 xz, float foot, thread float &rough) {
  float3 base = u[14].xyz;
  int kind = int(u[23].w + 0.5);
  float m = u[25].w;
  float2 x = xz / m;
  float f = foot / m;
  rough = clamp(u[22].w * 0.6 + 0.4, 0.05, 1.0);
  if (kind == 1) {
    // Concrete: broad stains, a mottle, and a fine grain.
    float broad = fbm2(x * 0.35, f * 0.35, 3);
    float mottle = fbm2(x * 3.0, f * 3.0, 4);
    float grain = mix(0.5, noise2(x * 60.0), 1.0 - smoothstep(0.3, 1.0, f * 60.0));
    float v = 0.9 + 0.22 * (broad - 0.5) + 0.12 * (mottle - 0.5) + 0.1 * (grain - 0.5);
    rough = clamp(rough + 0.15 * (mottle - 0.5), 0.05, 1.0);
    return base * v;
  }
  if (kind == 2) {
    // Boards 14 cm wide running along z, 1.8 m long, staggered; grain along each board.
    float w = 0.14, len = 1.8;
    float px = x.x / w;
    float idx = floor(px);
    float off = hash11(idx * 3.7 + 1.0) * len;
    float pz = (x.y + off) / len;
    float jdx = floor(pz);
    float tone = 0.78 + 0.4 * hash21(float2(idx, jdx));
    float grainFade = 1.0 - smoothstep(0.3, 1.0, f * 90.0);
    float streak = noise2(float2(x.x * 90.0, x.y * 1.5 + idx * 13.0));
    float ring = 0.5 + 0.5 * sin((x.x * 140.0 + 6.0 * noise2(float2(x.x * 12.0, x.y * 0.8 + idx))) );
    float grain = mix(0.5, 0.6 * streak + 0.4 * ring, grainFade);
    float side = lineMask(min(fract(px), 1.0 - fract(px)) * w, 0.0012, f);
    float end = lineMask(min(fract(pz), 1.0 - fract(pz)) * len, 0.001, f);
    float gap = max(side, end);
    rough = clamp(rough + 0.1 * (grain - 0.5), 0.05, 1.0);
    return base * tone * (0.82 + 0.36 * grain) * (1.0 - 0.75 * gap);
  }
  if (kind == 3) {
    // 60 cm tiles with 3 mm grout.
    float t = 0.6;
    float2 cell = x / t;
    float2 id = floor(cell);
    float2 fr = fract(cell);
    float d = min(min(fr.x, 1.0 - fr.x), min(fr.y, 1.0 - fr.y)) * t;
    float grout = lineMask(d, 0.0015, f);
    float tone = 0.92 + 0.12 * hash21(id);
    float speck = mix(0.5, fbm2(x * 9.0, f * 9.0, 3), 1.0);
    rough = mix(clamp(u[22].w * 0.5 + 0.15, 0.05, 1.0), 0.9, grout);
    return mix(base * tone * (0.94 + 0.12 * speck), base * 0.62, grout);
  }
  return base;
}

// MARK: light

// One directional light on a surface: diffuse plus a GGX highlight (the look's, shared with
// PaceMap: crates/look/src/shade.wgsl).
static float3 direct(float3 n, float3 v, float3 l, float3 color, float3 diffuse, float3 f0, float rough) {
  return look_direct(n, v, l, color, diffuse, f0, rough);
}


static float2 screenLocal(constant float4 *u, float3 p) {
  float3 d = p - u[16].xyz;
  return float2(dot(d, u[17].xyz), dot(d, u[18].xyz));
}

static float2 screenUV(constant float4 *u, float3 p) {
  float2 q = screenLocal(u, p);
  return float2(q.x / (2.0 * u[17].w) + 0.5, 0.5 - q.y / (2.0 * u[18].w));
}

static float sdRect(float2 q, float2 h, float r) {
  r = min(r, min(h.x, h.y));
  float2 d = abs(q) - (h - r);
  return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - r;
}

static float3 picture(texture2d<float> pic, float2 uv, float lod) {
  constexpr sampler s(address::clamp_to_edge, filter::linear, mip_filter::linear);
  return pic.sample(s, uv, level(lod)).rgb;
}

// The screen's own light on a surface near it, coloured by the part of the picture facing it.
static float3 spill(constant float4 *u, Tex tx, float3 p, float3 n) {
  float glow = u[5].w;
  if (glow <= 0.001) return float3(0.0);
  float3 L = u[16].xyz - p;
  float d2 = max(dot(L, L), 1e-4);
  L *= rsqrt(d2);
  float a = max(0.0, dot(n, L)) * max(0.0, dot(u[19].xyz, -L));
  if (a <= 0.0) return float3(0.0);
  float3 c = picture(tx.pic, clamp(screenUV(u, p), 0.0, 1.0), max(0.0, u[11].w - 2.0));
  float area = 4.0 * u[17].w * u[18].w;
  return glow * 1.8 * c * a * area / (3.14159 * d2 + area);
}

// A surface lit by the sun (with its shadow), the fill and rim lights, the sky above and the
// ground's bounce below, reflecting its surroundings, under an optional clear coat.
static float3 lit(constant float4 *u, Tex tx, float3 p, float3 n, float3 v,
                  float3 albedo, float rough, float metal, float coat, bool shadows, float occ) {
  float3 diffuse = albedo * (1.0 - metal);
  float3 f0 = mix(float3(0.04), albedo, metal);
  float3 sun = sunDir(u);
  float soft = u[4].w;
  float shadow = 1.0;
  if (shadows && dot(n, sun) > 0.0) shadow = softShadow(u, p + n * 0.002, sun, mix(48.0, 5.0, soft));
  float3 col = direct(n, v, sun, u[5].xyz * shadow, diffuse, f0, rough);
  col += direct(n, v, u[6].xyz, u[7].xyz, diffuse, f0, max(rough, 0.3));
  col += direct(n, v, u[8].xyz, u[9].xyz, diffuse, f0, max(rough, 0.25));
  float3 ambient;
  if (skyOn(u)) {
    // The photographed sky's own light from every side.
    ambient = skyAmbient(u, n);
  } else {
    // The sky from above, the sunlit ground from below.
    float3 bounce = u[14].xyz * (u[10].xyz * 0.5 + u[5].xyz * max(0.0, sun.y)) * 0.45;
    ambient = mix(bounce, u[10].xyz, 0.5 + 0.5 * n.y);
  }
  float nov = max(dot(n, v), 1e-3);
  float3 fr = look_reflectance(f0, rough, nov);
  col += diffuse * ambient * occ * (1.0 - fr);
  float3 r = reflect(-v, n);
  // A photographed sky is blurred to the highlight's width; a painted one has no blur, so a
  // rough surface sees the ambient instead.
  float3 seen = skyOn(u) ? surroundings(u, tx, r, rough)
                         : mix(surroundings(u, tx, r, rough), ambient, smoothstep(0.15, 0.85, rough));
  col += seen * fr * occ;
  col += (diffuse + f0) * spill(u, tx, p, n);
  if (coat > 0.001) {
    float fc = 0.04 + 0.96 * pow(1.0 - nov, 5.0);
    float3 glint = direct(n, v, sun, u[5].xyz * shadow, float3(0.0), float3(0.04), 0.06);
    col = col * (1.0 - fc * coat) + coat * (surroundings(u, tx, r, 0.06) * fc * occ + glint);
  }
  return col;
}

// The picture on the screen, the Dynamic Island over it, under glass.
static float3 screenColor(constant float4 *u, Tex tx, float3 p, float3 n, float3 v, float foot) {
  float cosv = max(0.0, dot(n, v));
  // Texels under one sample (a pixel holds `spp` of them), widened a little where the screen
  // turns away.
  float texels = u[23].z * foot / max(0.3, sqrt(cosv)) / sqrt(max(1.0, u[7].w));
  float lod = clamp(log2(max(texels, 1e-4)) - 0.25, 0.0, u[11].w);
  float3 c = picture(tx.pic, screenUV(u, p), lod);
  if (u[24].z > 0.0) {
    float d = sdRect(screenLocal(u, p) - u[24].xy, u[24].zw, u[25].x);
    float inside = clamp(0.5 - d / max(foot, 1e-5), 0.0, 1.0);
    c = mix(c, float3(0.002), inside);
  }
  float gloss = u[19].w;
  float fres = gloss * (0.04 + 0.96 * pow(1.0 - cosv, 5.0));
  float3 glint = direct(n, v, sunDir(u), u[5].xyz, float3(0.0), float3(0.04), 0.05) * gloss;
  // A bright window behind the camera would wash the picture out, as it does a real phone's;
  // a product shot flags it off: what the glass reflects is held under the screen's own white.
  float3 seen = surroundings(u, tx, reflect(-v, n), 0.03);
  seen *= min(1.0, 1.0 / max(look_luma(seen), 1e-4));
  return c * (1.0 - fres) + seen * fres + glint;
}

static float3 shadeDevice(constant float4 *u, Tex tx, int i, float3 p, float3 rd, float foot, bool full) {
  Part part = getPart(u, i);
  float3 n = partNormal(part, p);
  float3 v = -rd;
  float occ = full ? occlusion(u, p + n * 0.001, n, 0.012) : 1.0;
  float3 col = lit(u, tx, p, n, v, part.col, part.rough, part.metal, part.coat, full, occ);
  if (i == int(u[23].x) && dot(n, u[19].xyz) > 0.4) {
    float sd = sdRect(screenLocal(u, p), float2(u[17].w, u[18].w), u[16].w);
    float cover = clamp(0.5 - sd / max(foot, 1e-5), 0.0, 1.0);
    if (cover > 0.0) col = mix(col, screenColor(u, tx, p, n, v, foot), cover);
  }
  return col;
}

static float gridLines(float2 xz, float foot, float spacing, float width) {
  float2 f = abs(fract(xz / spacing + 0.5) - 0.5) * spacing;
  return lineMask(min(f.x, f.y), width, foot);
}

// A scanned surface at `xz` for a pixel `foot` wide: its colour, roughness, ambient occlusion and
// bumps from its maps, at its real size. A grain's repeats are broken up by blending copies
// shifted per patch of a slow noise (Quilez); boards and tiles repeat as they are.
static float3 scanned(constant float4 *u, Tex tx, float2 xz, float foot, thread float &rough,
                      thread float3 &n, thread float &ao) {
  constexpr sampler s(address::repeat, filter::linear, mip_filter::linear);
  float size = u[36].y;
  // A repeat may be taller or shorter than it is wide (u[38].y); 0 from no maps reads as square.
  float2 uv = xz / (size * float2(1.0, u[38].y > 0.0 ? u[38].y : 1.0));
  float lod = max(0.0, log2(max(foot / size * u[36].w, 1e-6)));
  float4 b, nm, a;
  if (u[36].z > 0.5) {
    float l = noise2(uv * 0.6) * 8.0;
    float i = floor(l), f = fract(l);
    float2 oa = sin(float2(3.0, 7.0) * i), ob = sin(float2(3.0, 7.0) * (i + 1.0));
    float4 ba = tx.base.sample(s, uv + oa, level(lod)), bb = tx.base.sample(s, uv + ob, level(lod));
    float w = smoothstep(0.2, 0.8, f - 0.1 * dot(ba.rgb - bb.rgb, float3(1.0)));
    b = mix(ba, bb, w);
    nm = mix(tx.nrm.sample(s, uv + oa, level(lod)), tx.nrm.sample(s, uv + ob, level(lod)), w);
    a = mix(tx.arm.sample(s, uv + oa, level(lod)), tx.arm.sample(s, uv + ob, level(lod)), w);
  } else {
    b = tx.base.sample(s, uv, level(lod));
    nm = tx.nrm.sample(s, uv, level(lod));
    a = tx.arm.sample(s, uv, level(lod));
  }
  ao = a.r;
  rough = clamp(a.g, 0.04, 1.0);
  // The maps' up is -z: rows run down the picture as z grows.
  n = look_normal_map(nm.rgb, float3(1.0, 0.0, 0.0), float3(0.0, 0.0, -1.0), float3(0.0, 1.0, 0.0), u[37].w);
  return b.rgb;
}

static float3 shadeFloor(constant float4 *u, Tex tx, float3 p, float3 rd, float t, float foot) {
  float3 n = float3(0.0, 1.0, 0.0);
  float3 v = -rd;
  float rough;
  float ao = 1.0;
  float3 albedo = u[36].x > 0.5 ? scanned(u, tx, p.xz, foot, rough, n, ao) : surface(u, p.xz, foot, rough);
  float3 glow = float3(0.0);
  float grid = u[15].w;
  if (grid > 0.001) {
    float g = max(gridLines(p.xz, foot, 0.25, 0.0025) * 0.6, gridLines(p.xz, foot, 1.0, 0.004));
    albedo = mix(albedo, u[15].xyz, g * grid * 0.6);
    glow = u[15].xyz * g * grid * 0.55;
  }
  bool near = t < 30.0;
  float occ = (near ? occlusion(u, p, float3(0.0, 1.0, 0.0), 0.05) : 1.0) * ao;
  float3 col = lit(u, tx, p, n, v, albedo, rough, 0.0, 0.0, near, occ) + glow;
  float reflect = u[14].w;
  if (reflect > 0.001 && near) {
    float k = reflect * mix(0.35, 1.0, pow(1.0 - max(0.0, v.y), 3.0));
    float3 r = float3(rd.x, -rd.y, rd.z);
    int hit;
    float tr = trace(u, p + n * 0.001, r, 30.0, hit);
    if (hit >= 0) {
      float3 seen = shadeDevice(u, tx, hit, p + r * tr, r, foot * (t + tr) / max(t, 1e-3), false);
      col = mix(col, seen, k * exp(-tr * (0.4 + rough * 6.0)));
    }
  }
  return col;
}

static float3 particles(constant float4 *u, float3 ro, float3 rd, float depth, float pixelAngle) {
  int count = int(u[20].w);
  if (count <= 0) return float3(0.0);
  float time = u[8].w;
  float acc = 0.0;
  for (int i = 0; i < count; i++) {
    float3 h = fract(sin(float3(i * 7.13 + 1.7, i * 7.13 + 3.01, i * 7.13 + 4.47)) * float3(43758.5453, 22578.1459, 19642.349));
    float3 pos = u[21].xyz + u[22].xyz * (h * 2.0 - 1.0);
    pos += float3(sin(time * 0.23 + h.y * 6.283), sin(time * 0.31 + h.z * 6.283), cos(time * 0.19 + h.x * 6.283)) * 0.07;
    float tp = dot(pos - ro, rd);
    if (tp < 0.1 || tp > depth) continue;
    float dd = length(pos - (ro + rd * tp));
    float size = u[21].w * (0.45 + 1.1 * h.z);
    float r = max(size, tp * pixelAngle * 0.7);
    if (dd > r * 3.0) continue;
    float twinkle = 0.65 + 0.35 * sin(time * (1.3 + h.x * 2.0) + h.y * 40.0);
    acc += exp(-dd * dd / (r * r)) * (size * size) / (r * r) * twinkle;
  }
  return u[20].xyz * acc * 1.4;
}

static float3 radiance(constant float4 *u, Tex tx, float3 ro, float3 rd, float pixelAngle, thread float &depth) {
  bool floorOn = u[13].w > 0.5;
  float tFloor = (floorOn && rd.y < -1e-6) ? -ro.y / rd.y : 1e9;
  int hit;
  float t = trace(u, ro, rd, min(tFloor, 60.0), hit);
  float3 col;
  if (hit >= 0) {
    depth = t;
    col = shadeDevice(u, tx, hit, ro + rd * t, rd, t * pixelAngle, true);
  } else if (tFloor < 1e8) {
    depth = min(tFloor, FAR);
    float3 p = ro + rd * tFloor;
    // A pixel's footprint grows as the floor turns away toward the horizon.
    float foot = tFloor * pixelAngle / max(0.004, -rd.y);
    col = shadeFloor(u, tx, p, rd, tFloor, foot);
    if (skyOn(u) && u[37].x > 0.0) {
      // Past the floor's reach, the sky's own photographed ground, laid on the floor as it was
      // under the camera; the world's shadows fall on it too.
      float3 pm = p / u[25].w;
      float own = 1.0 - smoothstep(u[37].z * 0.55, u[37].z, length(pm.xz));
      if (own < 1.0) {
        float3 ground = photo(u, tx, look_ground_dir(pm, rd, u[37].y, u[37].x), 1.0);
        float3 sun = sunDir(u);
        bool close = tFloor < 30.0;
        float shade = (close && sun.y > 0.0) ? softShadow(u, p + float3(0.0, 0.002, 0.0), sun, mix(48.0, 5.0, u[4].w)) : 1.0;
        float occ = close ? occlusion(u, p, float3(0.0, 1.0, 0.0), 0.05) : 1.0;
        float a = look_luma(skyAmbient(u, float3(0.0, 1.0, 0.0)));
        float k = look_luma(u[5].xyz) * max(sun.y, 0.0);
        ground *= (a * occ + k * shade) / max(a + k, 1e-4);
        col = mix(ground, col, own);
      }
    }
    // The air between: the floor fades into the haze with distance, all of it by the horizon.
    float metres = tFloor / u[25].w;
    float fog = u[12].w;
    float beta = 0.00012 + 0.006 * fog * fog;
    float air = 1.0 - exp(-metres * beta);
    // Where its pattern is finer than a pixel and the haze has taken most of it, it's the haze.
    col = mix(col, haze(u), clamp(air, 0.0, 1.0));
  } else {
    depth = FAR;
    col = sky(u, tx, rd, pixelAngle);
  }
  return col + particles(u, ro, rd, depth, pixelAngle);
}


kernel void environment(texture2d<float, access::sample> pic [[texture(0)]],
                        texture2d<float, access::write> color [[texture(1)]],
                        texture2d<float, access::write> blur [[texture(2)]],
                        texture2d<float, access::sample> skyMap [[texture(3)]],
                        texture2d<float, access::sample> base [[texture(4)]],
                        texture2d<float, access::sample> nrm [[texture(5)]],
                        texture2d<float, access::sample> arm [[texture(6)]],
                        constant float4 *u [[buffer(0)]],
                        uint2 gid [[thread_position_in_grid]]) {
  Tex tx = { pic, skyMap, base, nrm, arm };
  float W = u[2].w, H = u[3].w;
  if (gid.x >= uint(W) || gid.y >= uint(H)) return;
  float tanHalf = u[0].w, aspect = u[1].w;
  float3 eye = u[0].xyz, fwd = u[1].xyz, right = u[2].xyz, up = u[3].xyz;
  int spp = max(1, int(u[7].w));
  float pixelAngle = 2.0 * tanHalf / H;
  const float2 rotated[4] = { float2(0.375, 0.125), float2(0.875, 0.375), float2(0.125, 0.625), float2(0.625, 0.875) };
  float3 acc = float3(0.0);
  float depth = 0.0;
  for (int s = 0; s < spp; s++) {
    float2 j = spp == 1 ? float2(0.5) : (spp == 2 ? (s == 0 ? float2(0.25, 0.25) : float2(0.75, 0.75)) : rotated[s & 3]);
    // Row 0 is the bottom of the frame.
    float x = (2.0 * (float(gid.x) + j.x) / W - 1.0) * tanHalf * aspect;
    float y = (2.0 * (float(gid.y) + j.y) / H - 1.0) * tanHalf;
    float3 rd = normalize(fwd + right * x + up * y);
    float d;
    // The look's tone curve (neutral keeps the screen's colours; film rolls off like film).
    acc += look_tone(max(radiance(u, tx, eye, rd, pixelAngle, d) * u[9].w, 0.0), u[38].x);
    depth += d;
  }
  float3 col = acc / float(spp);
  depth /= float(spp);
  float focus = u[10].w;
  // Behind the subject the blur levels off, as a real lens's does, so the horizon stays a
  // horizon; in front of it, it grows.
  float coc = depth > focus ? min(0.45, (1.0 - focus / depth) * 1.1) : clamp((focus / max(depth, 1e-3) - 1.0) * 1.6, 0.0, 1.0);
  color.write(float4(col, 1.0), gid);
  blur.write(float4(coc, coc, coc, 1.0), gid);
}
"""
