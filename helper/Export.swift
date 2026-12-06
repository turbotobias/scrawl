@preconcurrency import AVFoundation
import AppKit
import CoreImage
import CoreVideo

// `scrawl-helper export PLAN.json`: renders a bundle's recording as one shareable .mp4.
//
// Rust (src/export) decides what to show and writes the plan: the crop, an optional camera
// rectangle per time, the annotations as vectors, and which audio to use. This only renders it:
//
//   AVAssetReader (hardware decode, BGRA)  →  Core Image (crop / camera rectangle, GPU)
//   →  Core Graphics (ink, laser, ripples, drawn into the same pixel buffer)
//   →  AVAssetWriter (hardware H.264 / HEVC) + AAC audio from an AVMutableComposition.
//
// Screen recordings only deliver a frame when the screen changes, so output is a constant frame
// rate: each tick shows the latest source frame, which lets the camera and the ink move while the
// screen holds still. Every time in the plan is on the video's own clock (the first frame is 0).
// Progress is `{"progress": 0…1}` lines, then `{"done": {...}}`.

struct ExportPlan: Decodable {
  var video: String
  var out: String
  var audio: String?
  var audioStartMs: Int
  var audioLengthMs: Int
  var width: Int
  var height: Int
  var fps: Int
  var codec: String
  var durationMs: Int
  var crop: [Double]
  var camera: [[Double]]?
  var ink: Ink
  /// The part of the video kept (video clock); absent means all of it.
  var startMs: Int?
  var endMs: Int?
  var cursor: Pointer?
  var frame: Frame?
  /// Studio's 3D surroundings (helper/Environment.swift); the picture is then its screen.
  var environment: Environment?
  /// Studio's story: the output runs on its clock, showing the video's pieces in order.
  var story: Story?

  struct Story: Decodable {
    /// `[from, to, length]`: video `from..to` played over `length` ms (held when `from == to`).
    var cut: [[Double]]
    var lengthMs: Double
    /// The audio is the recording's: only the pieces played in real time sound.
    var audioCut: Bool

    /// The video time shown at story time `t`.
    func video(at t: Double) -> Double {
      var at = 0.0
      for row in cut where row.count == 3 {
        if t < at + row[2] {
          let f = min(1, max(0, (t - at) / max(1, row[2])))
          return row[0] + f * (row[1] - row[0])
        }
        at += row[2]
      }
      return cut.last.map { $0[1] } ?? t
    }

    /// The pieces played in real time: `(from, to, at)`, at in story time.
    var voiced: [(Double, Double, Double)] {
      var at = 0.0
      var out: [(Double, Double, Double)] = []
      for row in cut where row.count == 3 {
        if row[1] > row[0], abs(row[2] - (row[1] - row[0])) <= 1 { out.append((row[0], row[1], at)) }
        at += row[2]
      }
      return out
    }

    /// The part of the video it shows.
    var range: (Double, Double) {
      (cut.map { $0[0] }.min() ?? 0, cut.map { $0[1] }.max() ?? 0)
    }
  }

  /// Studio's drawn pointer: rows `[t, x, y, shape, alpha, scale]`.
  struct Pointer: Decodable {
    var shapes: [PointerShape]
    var frames: [[Double]]
    var ptPx: Double
    var size: Double
  }
  struct PointerShape: Decodable {
    var file: String
    var size: [Double]
    var hotspot: [Double]
  }
  /// The picture inset on a wallpaper (output pixels, top-left origin).
  struct Frame: Decodable {
    var inset: [Double]
    var radius: Double
    var shadow: Bool
    var colors: [[Double]]
  }

  struct Ink: Decodable {
    var k: Double
    var pinScale: Double
    var strokes: [Stroke]
    var pins: [Pin]
    var lasers: [Laser]
    var ripples: [Ripple]
    var trails: [Trail]
  }
  struct Stroke: Decodable {
    var snaps: [Snap]
    var fadeAt: Double
    var fadeMs: Double
  }
  struct Snap: Decodable {
    var t: Double
    var poly: [Double]
  }
  struct Pin: Decodable {
    var x: Double, y: Double
    var n: Int
    var t: Double
    var fadeAt: Double
    var fadeMs: Double
  }
  struct Laser: Decodable { var frames: [LaserFrame] }
  struct LaserFrame: Decodable {
    var t: Double
    var pts: [Double]
  }
  struct Ripple: Decodable {
    var x: Double, y: Double
    var t: Double
  }
  struct Trail: Decodable {
    var pts: [Double]
    var t: Double
    var t1: Double
  }
}

/// Maps the capture's normalized coordinates to output pixels (y down) for one camera rectangle.
struct ExportView {
  let sourceW: Double, sourceH: Double
  let originX: Double, originY: Double
  let scaleX: Double, scaleY: Double
  /// Where the picture's top-left corner is in the output.
  let offsetX: Double, offsetY: Double
  var scale: Double { (scaleX + scaleY) / 2 }

  init(sourceW: Double, sourceH: Double, rect: [Double], outW: Double, outH: Double, offsetX: Double = 0, offsetY: Double = 0) {
    self.sourceW = sourceW
    self.sourceH = sourceH
    originX = rect[0] * sourceW
    originY = rect[1] * sourceH
    scaleX = outW / max(1, (rect[2] - rect[0]) * sourceW)
    scaleY = outH / max(1, (rect[3] - rect[1]) * sourceH)
    self.offsetX = offsetX
    self.offsetY = offsetY
  }

  func point(_ x: Double, _ y: Double) -> CGPoint {
    CGPoint(x: (x * sourceW - originX) * scaleX + offsetX, y: (y * sourceH - originY) * scaleY + offsetY)
  }
}

/// Draws one frame of a plan: the camera's view of the recording, set on its wallpaper with
/// rounded corners and a shadow (or on the screen of a device in an environment), then the ink
/// and the drawn pointer. Export renders it at full size into the encoder's buffers; Studio's
/// preview at `scale` through AVPlayer.
final class PlanRenderer: @unchecked Sendable {
  let plan: ExportPlan
  let scale: Double
  let width: Double, height: Double
  /// The picture's rectangle: in the output (top-left origin), or with an environment, the whole
  /// of the screen's texture.
  let inset: CGRect
  let radius: Double
  let environment: EnvironmentRenderer?
  private let wallpaper: CIImage?
  private let shadow: CIImage?
  private let mask: CIImage?
  private let pointerImages: [CGImage?]

  init(plan: ExportPlan, scale: Double = 1, preview: Bool = false) {
    self.plan = plan
    self.scale = scale
    width = (Double(plan.width) * scale).rounded()
    height = (Double(plan.height) * scale).rounded()
    let canvas = CGRect(x: 0, y: 0, width: width, height: height)
    if let scene = plan.environment, scene.picture.count == 2 {
      let (pw, ph) = ((Double(scene.picture[0]) * scale).rounded(), (Double(scene.picture[1]) * scale).rounded())
      inset = CGRect(x: 0, y: 0, width: max(2, pw), height: max(2, ph))
      radius = 0
      wallpaper = nil
      shadow = nil
      mask = nil
      environment = EnvironmentRenderer(scene: scene, width: Int(width), height: Int(height),
                                        pictureW: Int(inset.width), pictureH: Int(inset.height),
                                        samples: preview ? 2 : 4)
    } else if let frame = plan.frame, frame.inset.count == 4 {
      environment = nil
      inset = CGRect(x: frame.inset[0] * scale, y: frame.inset[1] * scale, width: frame.inset[2] * scale, height: frame.inset[3] * scale)
      radius = frame.radius * scale
      let ciInset = CGRect(x: inset.minX, y: height - inset.maxY, width: inset.width, height: inset.height)
      func color(_ c: [Double]) -> CIColor {
        CIColor(red: c.count > 0 ? c[0] : 0, green: c.count > 1 ? c[1] : 0, blue: c.count > 2 ? c[2] : 0)
      }
      let gradient = CIFilter(name: "CILinearGradient", parameters: [
        "inputPoint0": CIVector(x: 0, y: height),
        "inputPoint1": CIVector(x: width, y: 0),
        "inputColor0": color(frame.colors.first ?? [0, 0, 0]),
        "inputColor1": color(frame.colors.last ?? [0, 0, 0]),
      ])?.outputImage?.cropped(to: canvas)
      let rounded = CIFilter(name: "CIRoundedRectangleGenerator", parameters: [
        "inputExtent": CIVector(cgRect: ciInset),
        "inputRadius": radius,
        "inputColor": CIColor.white,
      ])?.outputImage
      mask = rounded
      let short = min(width, height)
      if frame.shadow, let rounded {
        let dark = rounded.applyingFilter("CIColorMatrix", parameters: [
          "inputRVector": CIVector(x: 0, y: 0, z: 0, w: 0),
          "inputGVector": CIVector(x: 0, y: 0, z: 0, w: 0),
          "inputBVector": CIVector(x: 0, y: 0, z: 0, w: 0),
          "inputAVector": CIVector(x: 0, y: 0, z: 0, w: 0.42),
        ])
        shadow = dark.clampedToExtent()
          .applyingGaussianBlur(sigma: short * 0.022)
          .cropped(to: dark.extent.insetBy(dx: -short * 0.08, dy: -short * 0.08))
          .transformed(by: CGAffineTransform(translationX: 0, y: -short * 0.012))
          .cropped(to: canvas)
      } else {
        shadow = nil
      }
      wallpaper = gradient
    } else {
      environment = nil
      inset = canvas
      radius = 0
      wallpaper = nil
      shadow = nil
      mask = nil
    }
    pointerImages = (plan.cursor?.shapes ?? []).map { shape in
      guard let image = NSImage(contentsOfFile: shape.file) else { return nil }
      var rect = CGRect(origin: .zero, size: image.size)
      return image.cgImage(forProposedRect: &rect, context: nil, hints: nil)
    }
  }

  /// The output's clock: the story's, or the kept part of the video.
  var startMs: Double { plan.story == nil ? Double(plan.startMs ?? 0) : 0 }
  var endMs: Double { plan.story?.lengthMs ?? Double(plan.endMs ?? plan.durationMs) }

  /// The video time shown at output time `t` (the same without a story).
  func videoMs(_ t: Double) -> Double { plan.story?.video(at: t) ?? t }

  func cameraRect(at ms: Double) -> [Double] {
    guard let keys = plan.camera, !keys.isEmpty else { return plan.crop }
    var lo = 0, hi = keys.count - 1
    if ms <= keys[0][0] { return Array(keys[0][1...4]) }
    if ms >= keys[hi][0] { return Array(keys[hi][1...4]) }
    while lo < hi - 1 {
      let mid = (lo + hi) / 2
      if keys[mid][0] <= ms { lo = mid } else { hi = mid }
    }
    let (a, b) = (keys[lo], keys[hi])
    let f = (ms - a[0]) / max(1e-6, b[0] - a[0])
    return (1...4).map { a[$0] + (b[$0] - a[$0]) * f }
  }

  func view(sourceW: Double, sourceH: Double, ms: Double) -> ExportView {
    ExportView(sourceW: sourceW, sourceH: sourceH, rect: cameraRect(at: ms),
               outW: inset.width, outH: inset.height, offsetX: inset.minX, offsetY: inset.minY)
  }

  /// The camera's view of `source` set on the wallpaper (Core Image, y up).
  func picture(_ source: CIImage, sourceW: Double, sourceH: Double, ms: Double) -> CIImage {
    let rect = cameraRect(at: ms)
    let view = view(sourceW: sourceW, sourceH: sourceH, ms: ms)
    // With an environment the picture is the screen's texture on its own: its canvas is the
    // inset, not the output (the ink drawn over it is that size too).
    let canvasH = environment == nil ? height : inset.height
    let ciInset = CGRect(x: inset.minX, y: canvasH - inset.maxY, width: inset.width, height: inset.height)
    // Core Image has y up: the rectangle's bottom edge is `sh - y1`.
    var image = source
      .transformed(by: CGAffineTransform(translationX: -source.extent.minX - view.originX, y: -source.extent.minY - (sourceH - rect[3] * sourceH)))
      .transformed(by: CGAffineTransform(scaleX: view.scaleX, y: view.scaleY))
      .cropped(to: CGRect(x: 0, y: 0, width: inset.width, height: inset.height))
      .transformed(by: CGAffineTransform(translationX: ciInset.minX, y: ciInset.minY))
    guard let wallpaper else { return image }
    if let mask {
      image = image.applyingFilter("CIBlendWithMask", parameters: [
        kCIInputBackgroundImageKey: CIImage.empty(),
        kCIInputMaskImageKey: mask,
      ])
    }
    var under = wallpaper
    if let shadow { under = shadow.composited(over: under) }
    return image.composited(over: under).cropped(to: CGRect(x: 0, y: 0, width: width, height: height))
  }

  /// The ink and the pointer, into a top-left-origin context the size of the output.
  func drawOverlay(_ ctx: CGContext, view: ExportView, ms: Double) {
    ctx.saveGState()
    if radius > 0 {
      ctx.addPath(CGPath(roundedRect: inset, cornerWidth: radius, cornerHeight: radius, transform: nil))
      ctx.clip()
    } else if plan.frame != nil {
      ctx.clip(to: inset)
    }
    ExportInk.draw(ctx, t: ms, view: view, ink: plan.ink)
    drawPointer(ctx, view: view, ms: ms)
    ctx.restoreGState()
  }

  /// The pointer row at `ms`, interpolated (rows are thinned to where something changes).
  func pointer(at ms: Double) -> (x: Double, y: Double, shape: Int, alpha: Double, scale: Double)? {
    guard let rows = plan.cursor?.frames, let first = rows.first, first.count >= 6 else { return nil }
    if ms <= first[0] { return (first[1], first[2], Int(first[3]), first[4], first[5]) }
    var lo = 0, hi = rows.count - 1
    if ms >= rows[hi][0] { let r = rows[hi]; return (r[1], r[2], Int(r[3]), r[4], r[5]) }
    while lo < hi - 1 {
      let mid = (lo + hi) / 2
      if rows[mid][0] <= ms { lo = mid } else { hi = mid }
    }
    let (a, b) = (rows[lo], rows[hi])
    let f = (ms - a[0]) / max(1e-6, b[0] - a[0])
    func mix(_ i: Int) -> Double { a[i] + (b[i] - a[i]) * f }
    return (mix(1), mix(2), Int(a[3]), mix(4), mix(5))
  }

  private func drawPointer(_ ctx: CGContext, view: ExportView, ms: Double) {
    guard let cursor = plan.cursor, let p = pointer(at: ms), p.alpha > 0.01 else { return }
    let tip = view.point(p.x, p.y)
    let k = cursor.ptPx * view.scale * cursor.size * p.scale
    ctx.saveGState()
    ctx.setAlpha(p.alpha)
    if p.shape >= 0, p.shape < cursor.shapes.count, let image = pointerImages[p.shape] {
      let shape = cursor.shapes[p.shape]
      let rect = CGRect(x: tip.x - shape.hotspot[0] * k, y: tip.y - shape.hotspot[1] * k,
                        width: shape.size[0] * k, height: shape.size[1] * k)
      ctx.interpolationQuality = .high
      ctx.translateBy(x: rect.minX, y: rect.maxY)
      ctx.scaleBy(x: 1, y: -1)
      ctx.draw(image, in: CGRect(origin: .zero, size: rect.size))
    } else {
      // The classic arrow, tip at the hot spot, 17 points tall.
      let path = CGMutablePath()
      let pts: [(Double, Double)] = [(0, 0), (0, 16), (4, 12.5), (6.8, 18.5), (9.4, 17.4), (6.7, 11.6), (11.8, 11.6)]
      path.move(to: CGPoint(x: tip.x, y: tip.y))
      for (x, y) in pts.dropFirst() { path.addLine(to: CGPoint(x: tip.x + x * k, y: tip.y + y * k)) }
      path.closeSubpath()
      ctx.addPath(path)
      ctx.setFillColor(CGColor(gray: 0, alpha: 1))
      ctx.setStrokeColor(CGColor(gray: 1, alpha: 1))
      ctx.setLineWidth(1.2 * k)
      ctx.setLineJoin(.round)
      ctx.drawPath(using: .fillStroke)
    }
    ctx.restoreGState()
  }

  /// One finished frame as a Core Image image: the preview, and the export with an environment.
  /// `ms` is the video's time (the picture, ink, pointer); `scene` the output's (the 3D camera),
  /// which differ in a story.
  func frame(source: CIImage, ms: Double, scene: Double? = nil) -> CIImage {
    let flat = flatFrame(source: source, ms: ms)
    guard plan.environment != nil else { return flat }
    if let environment, let image = environment.render(picture: flat, ms: scene ?? ms) { return image }
    // No GPU: the picture, filling the frame.
    return flat.transformed(by: CGAffineTransform(scaleX: width / max(1, inset.width), y: height / max(1, inset.height)))
  }

  /// The picture with the ink and the pointer drawn on it (the whole frame, without an environment).
  private func flatFrame(source: CIImage, ms: Double) -> CIImage {
    let (sw, sh) = (source.extent.width, source.extent.height)
    var image = picture(source, sourceW: sw, sourceH: sh, ms: ms)
    let (w, h) = environment == nil ? (Int(width), Int(height)) : (Int(inset.width), Int(inset.height))
    guard plan.cursor != nil || hasInk(at: ms),
          let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                              space: CGColorSpace(name: CGColorSpace.sRGB)!,
                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
    else { return image }
    ctx.translateBy(x: 0, y: Double(h))
    ctx.scaleBy(x: 1, y: -1)
    ctx.setShouldAntialias(true)
    drawOverlay(ctx, view: view(sourceW: sw, sourceH: sh, ms: ms), ms: ms)
    if let overlay = ctx.makeImage() {
      image = CIImage(cgImage: overlay).composited(over: image)
    }
    return image
  }

  private func hasInk(at ms: Double) -> Bool {
    let ink = plan.ink
    return !ink.strokes.isEmpty || !ink.pins.isEmpty || !ink.lasers.isEmpty || !ink.ripples.isEmpty || !ink.trails.isEmpty
  }
}

enum ExportInk {
  static let red = (r: 1.0, g: 59.0 / 255, b: 48.0 / 255)

  static func fade(_ t: Double, at: Double, over: Double) -> Double {
    if t <= at { return 1 }
    let u = min(1, (t - at) / max(1, over))
    return 1 - u * u * (3 - 2 * u)
  }

  static func draw(_ ctx: CGContext, t: Double, view: ExportView, ink: ExportPlan.Ink) {
    let s = view.scale
    let k = ink.k
    ctx.setLineCap(.round)
    ctx.setLineJoin(.round)

    for stroke in ink.strokes {
      guard let first = stroke.snaps.first, t >= first.t else { continue }
      let alpha = fade(t, at: stroke.fadeAt, over: stroke.fadeMs)
      guard alpha > 0.002 else { continue }
      var lo = 0, hi = stroke.snaps.count - 1
      while lo < hi {
        let mid = (lo + hi + 1) / 2
        if stroke.snaps[mid].t <= t { lo = mid } else { hi = mid - 1 }
      }
      let poly = stroke.snaps[lo].poly
      guard poly.count >= 6 else { continue }
      ctx.beginPath()
      ctx.move(to: view.point(poly[0], poly[1]))
      var i = 2
      while i + 1 < poly.count {
        ctx.addLine(to: view.point(poly[i], poly[i + 1]))
        i += 2
      }
      ctx.closePath()
      ctx.setFillColor(CGColor(red: red.r, green: red.g, blue: red.b, alpha: alpha))
      ctx.fillPath()
    }

    for pin in ink.pins where t >= pin.t {
      let alpha = fade(t, at: pin.fadeAt, over: pin.fadeMs)
      guard alpha > 0.002 else { continue }
      let pop = min(1, (t - pin.t) / 160)
      let grow = 1 - pow(1 - pop, 3)
      let scale = ink.pinScale * s * (0.6 + 0.4 * grow)
      let c = view.point(pin.x, pin.y)
      let radius = 13 * scale
      func disc(_ r: Double, _ color: CGColor) {
        ctx.setFillColor(color)
        ctx.fillEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
      }
      disc(radius + 2.5 * scale, CGColor(red: 1, green: 1, blue: 1, alpha: alpha * grow))
      disc(radius, CGColor(red: red.r, green: red.g, blue: red.b, alpha: alpha * grow))
      let label = String(pin.n) as NSString
      var size = 16 * scale
      let attrs: (Double) -> [NSAttributedString.Key: Any] = {
        [.font: NSFont.systemFont(ofSize: $0, weight: .bold), .foregroundColor: NSColor(white: 1, alpha: alpha * grow)]
      }
      let width = label.size(withAttributes: attrs(size)).width
      if width > radius * 1.65 { size *= radius * 1.65 / width }
      let measured = label.size(withAttributes: attrs(size))
      NSGraphicsContext.saveGraphicsState()
      NSGraphicsContext.current = NSGraphicsContext(cgContext: ctx, flipped: true)
      label.draw(at: CGPoint(x: c.x - measured.width / 2, y: c.y - measured.height / 2), withAttributes: attrs(size))
      NSGraphicsContext.restoreGraphicsState()
    }

    for laser in ink.lasers {
      guard let first = laser.frames.first, let last = laser.frames.last, t >= first.t, t <= last.t else { continue }
      var lo = 0, hi = laser.frames.count - 1
      while lo < hi {
        let mid = (lo + hi + 1) / 2
        if laser.frames[mid].t <= t { lo = mid } else { hi = mid - 1 }
      }
      let pts = laser.frames[lo].pts
      var points: [(CGPoint, Double)] = []
      var i = 0
      while i + 2 < pts.count {
        points.append((view.point(pts[i], pts[i + 1]), pts[i + 2]))
        i += 3
      }
      drawLaser(ctx, points: points, unit: k * s)
    }

    // Clicks pulse once, small and thin, and are gone in 350 ms; nothing click-related lingers
    // over what's shown (`render::draw_click_ripple` is the keyframe's still version).
    let blue = (r: 0.0, g: 136.0 / 255, b: 1.0)
    func ring(_ c: CGPoint, _ r: Double, _ width: Double, _ color: CGColor) {
      ctx.setLineWidth(width)
      ctx.setStrokeColor(color)
      ctx.strokeEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
    }
    func dot(_ c: CGPoint, _ r: Double, _ color: CGColor) {
      ctx.setFillColor(color)
      ctx.fillEllipse(in: CGRect(x: c.x - r, y: c.y - r, width: 2 * r, height: 2 * r))
    }
    let u = k * s
    for ripple in ink.ripples {
      let age = t - ripple.t
      guard age >= 0, age < 350 else { continue }
      let p = age / 350
      let grow = 1 - pow(1 - p, 3)
      let a = (1 - p) * (1 - p)
      let c = view.point(ripple.x, ripple.y)
      let radius = (4 + 10 * grow) * u
      ring(c, radius + 1.1 * u, 0.9 * u, CGColor(red: 1, green: 1, blue: 1, alpha: 0.35 * a))
      ring(c, radius, 1.3 * u, CGColor(red: blue.r, green: blue.g, blue: blue.b, alpha: 0.75 * a))
    }

    for trail in ink.trails {
      guard t >= trail.t else { continue }
      let alpha = fade(t, at: trail.t1 + 100, over: 250)
      guard alpha > 0.002 else { continue }
      let progress = trail.t1 > trail.t ? min(1, (t - trail.t) / (trail.t1 - trail.t)) : 1
      var points: [CGPoint] = []
      var i = 0
      while i + 1 < trail.pts.count {
        points.append(view.point(trail.pts[i], trail.pts[i + 1]))
        i += 2
      }
      guard points.count >= 2 else { continue }
      let upto = progress * Double(points.count - 1)
      let whole = Int(upto)
      var shown = Array(points[0...whole])
      if whole + 1 < points.count {
        let f = upto - Double(whole)
        let (a, b) = (points[whole], points[whole + 1])
        shown.append(CGPoint(x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f))
      }
      for (width, color) in [(3.0, CGColor(red: 1, green: 1, blue: 1, alpha: 0.22 * alpha)),
                             (1.6, CGColor(red: blue.r, green: blue.g, blue: blue.b, alpha: 0.7 * alpha))] {
        ctx.setLineWidth(width * u)
        ctx.setStrokeColor(color)
        ctx.beginPath()
        ctx.addLines(between: shown)
        ctx.strokePath()
      }
      let (start, head) = (shown[0], shown[shown.count - 1])
      dot(start, 1.3 * u, CGColor(red: blue.r, green: blue.g, blue: blue.b, alpha: 0.9 * alpha))
      dot(head, 2.0 * u, CGColor(red: blue.r, green: blue.g, blue: blue.b, alpha: 0.8 * alpha))
    }
  }

  /// A tapered capsule from `a` (radius r0) to `b` (radius r1).
  static func capsule(_ ctx: CGContext, _ a: CGPoint, _ b: CGPoint, _ r0: Double, _ r1: Double, _ color: CGColor) {
    ctx.setFillColor(color)
    let dx = b.x - a.x, dy = b.y - a.y
    let length = hypot(dx, dy)
    if length > 0.001 {
      let nx = -dy / length, ny = dx / length
      ctx.beginPath()
      ctx.move(to: CGPoint(x: a.x + nx * r0, y: a.y + ny * r0))
      ctx.addLine(to: CGPoint(x: b.x + nx * r1, y: b.y + ny * r1))
      ctx.addLine(to: CGPoint(x: b.x - nx * r1, y: b.y - ny * r1))
      ctx.addLine(to: CGPoint(x: a.x - nx * r0, y: a.y - ny * r0))
      ctx.closePath()
      ctx.fillPath()
    }
    ctx.fillEllipse(in: CGRect(x: a.x - r0, y: a.y - r0, width: 2 * r0, height: 2 * r0))
    ctx.fillEllipse(in: CGRect(x: b.x - r1, y: b.y - r1, width: 2 * r1, height: 2 * r1))
  }

  /// The laser trail with the keyframe renderer's four layers (`render::draw_laser`).
  static func drawLaser(_ ctx: CGContext, points: [(CGPoint, Double)], unit: Double) {
    guard !points.isEmpty else { return }
    func rgb(_ r: Double, _ g: Double, _ b: Double, _ a: Double) -> CGColor {
      CGColor(red: r / 255, green: g / 255, blue: b / 255, alpha: a)
    }
    let layers: [(Double, Double, Double, (Double, Double, Double))] = [
      (7.5, 0.08, 1.1, (255, 22, 38)),
      (4.2, 0.22, 1.2, (255, 36, 48)),
      (2.1, 0.78, 1.3, (255, 59, 48)),
      (0.95, 0.92, 1.5, (255, 245, 245)),
    ]
    for (radius, alpha, power, c) in layers {
      let r = radius * unit
      if points.count == 1 {
        let (p, life) = points[0]
        ctx.setFillColor(rgb(c.0, c.1, c.2, alpha * pow(life, power)))
        ctx.fillEllipse(in: CGRect(x: p.x - r, y: p.y - r, width: 2 * r, height: 2 * r))
      }
      for i in 0..<max(0, points.count - 1) {
        let (a, fa) = points[i], (b, fb) = points[i + 1]
        capsule(ctx, a, b, r * pow(fa, 0.7), r * pow(fb, 0.7), rgb(c.0, c.1, c.2, alpha * pow((fa + fb) / 2, power)))
      }
    }
    if let (tip, life) = points.last, life > 0.2 {
      let heads: [(Double, Double, (Double, Double, Double))] = [
        (9.5, 0.14 * life, (255, 20, 36)),
        (5.5, 0.34 * life, (255, 36, 48)),
        (3.0, 0.88 * life, (255, 59, 48)),
        (1.5, life, (255, 255, 255)),
      ]
      for (radius, alpha, c) in heads {
        let r = radius * unit
        ctx.setFillColor(rgb(c.0, c.1, c.2, alpha))
        ctx.fillEllipse(in: CGRect(x: tip.x - r, y: tip.y - r, width: 2 * r, height: 2 * r))
      }
    }
  }
}

final class ExportFrames: @unchecked Sendable {
  let plan: ExportPlan
  let renderer: PlanRenderer
  let reader: AVAssetReader
  let output: AVAssetReaderTrackOutput
  let writerInput: AVAssetWriterInput
  let adaptor: AVAssetWriterInputPixelBufferAdaptor
  let ci = CIContext(options: [.cacheIntermediates: false])
  let space709 = CGColorSpace(name: CGColorSpace.itur_709)!
  let space = CGColorSpace(name: CGColorSpace.sRGB)!
  let total: Int
  var tick = 0
  var current: CVPixelBuffer?
  var pending: (CVPixelBuffer, Double)?
  var sourceDone = false

  init(plan: ExportPlan, reader: AVAssetReader, output: AVAssetReaderTrackOutput, writerInput: AVAssetWriterInput, adaptor: AVAssetWriterInputPixelBufferAdaptor) {
    self.plan = plan
    self.reader = reader
    self.output = output
    self.writerInput = writerInput
    self.adaptor = adaptor
    renderer = PlanRenderer(plan: plan)
    total = Int(((renderer.endMs - renderer.startMs) * Double(plan.fps) / 1000).rounded(.up))
    advance()
  }

  /// Reads the next source frame into `pending` with its time in ms.
  private func advance() {
    guard !sourceDone, let sample = output.copyNextSampleBuffer() else {
      sourceDone = true
      pending = nil
      return
    }
    guard let buffer = CMSampleBufferGetImageBuffer(sample) else { return advance() }
    pending = (buffer, CMSampleBufferGetPresentationTimeStamp(sample).seconds * 1000)
  }

  /// Appends frames while the encoder wants them. Returns when finished or the input is full.
  func pump(done: () -> Void) {
    while writerInput.isReadyForMoreMediaData {
      // Each frame's Core Image and Metal objects go as soon as it is written. A 4K scene makes
      // two 66 MB textures a frame and the encoder can ask for hundreds of frames before this
      // returns, so without a pool of its own the helper ran out of memory and was killed.
      let more = autoreleasepool { appendFrame() }
      if !more {
        writerInput.markAsFinished()
        done()
        return
      }
    }
  }

  /// Renders and appends the next frame; false when there is none (or it failed).
  private func appendFrame() -> Bool {
    if tick >= total { return false }
    let scene = renderer.startMs + Double(tick) * 1000 / Double(plan.fps)
    let ms = renderer.videoMs(scene)
    while let next = pending, next.1 <= ms + 0.5 {
      current = next.0
      advance()
    }
    if current == nil, let next = pending { current = next.0 }
    guard let source = current, let pool = adaptor.pixelBufferPool else { return false }
    var target: CVPixelBuffer?
    CVPixelBufferPoolCreatePixelBuffer(nil, pool, &target)
    guard let out = target else { return false }
    render(source: source, into: out, ms: ms, scene: scene)
    let time = CMTime(value: CMTimeValue(tick), timescale: CMTimeScale(plan.fps))
    if !adaptor.append(out, withPresentationTime: time) { return false }
    tick += 1
    if tick % 120 == 0 { emit(["progress": Double(tick) / Double(total)]) }
    return true
  }

  private func render(source: CVPixelBuffer, into out: CVPixelBuffer, ms: Double, scene: Double) {
    let sw = Double(CVPixelBufferGetWidth(source)), sh = Double(CVPixelBufferGetHeight(source))
    let (ow, oh) = (Double(plan.width), Double(plan.height))
    let environment = renderer.plan.environment != nil
    let image = environment
      ? renderer.frame(source: CIImage(cvPixelBuffer: source), ms: ms, scene: scene)
      : renderer.picture(CIImage(cvPixelBuffer: source), sourceW: sw, sourceH: sh, ms: ms)
    ci.render(image, to: out, bounds: CGRect(x: 0, y: 0, width: ow, height: oh), colorSpace: space709)
    CVBufferSetAttachment(out, kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2, .shouldPropagate)
    CVBufferSetAttachment(out, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2, .shouldPropagate)
    CVBufferSetAttachment(out, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2, .shouldPropagate)
    // With an environment the ink and the pointer are on the screen already.
    if environment { return }

    CVPixelBufferLockBaseAddress(out, [])
    defer { CVPixelBufferUnlockBaseAddress(out, []) }
    guard let base = CVPixelBufferGetBaseAddress(out),
          let ctx = CGContext(data: base, width: plan.width, height: plan.height, bitsPerComponent: 8,
                              bytesPerRow: CVPixelBufferGetBytesPerRow(out), space: space,
                              bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)
    else { return }
    ctx.translateBy(x: 0, y: oh)
    ctx.scaleBy(x: 1, y: -1)
    ctx.setShouldAntialias(true)
    renderer.drawOverlay(ctx, view: renderer.view(sourceW: sw, sourceH: sh, ms: ms), ms: ms)
  }
}

enum Exporter {
  static func cm(_ ms: Int) -> CMTime { CMTime(value: CMTimeValue(ms), timescale: 1000) }

  /// `still PLAN.json --at MS --out FILE.png`: the finished frame at `ms` (video clock, or the
  /// story's with a story).
  static func still(plan url: URL, ms scene: Double, out: URL) async throws {
    let plan = try JSONDecoder().decode(ExportPlan.self, from: Data(contentsOf: url))
    let asset = AVURLAsset(url: URL(filePath: plan.video))
    let generator = AVAssetImageGenerator(asset: asset)
    generator.requestedTimeToleranceBefore = CMTime(value: 1, timescale: 10)
    generator.requestedTimeToleranceAfter = .zero
    let renderer = PlanRenderer(plan: plan)
    let ms = renderer.videoMs(scene)
    let (cg, _) = try await generator.image(at: CMTime(seconds: ms / 1000, preferredTimescale: 600))
    let image = renderer.frame(source: CIImage(cgImage: cg), ms: ms, scene: scene)
      .cropped(to: CGRect(x: 0, y: 0, width: renderer.width, height: renderer.height))
    let ci = CIContext(options: [.cacheIntermediates: false])
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    try ci.writePNGRepresentation(of: image, to: out, format: .RGBA8, colorSpace: space)
    emit(["width": Int(renderer.width), "height": Int(renderer.height), "out": out.path])
  }

  static func run(plan url: URL) async throws {
    let plan = try JSONDecoder().decode(ExportPlan.self, from: Data(contentsOf: url))
    guard plan.crop.count == 4 else { throw HelperError("The plan has no crop") }
    let outURL = URL(filePath: plan.out)
    try? FileManager.default.removeItem(at: outURL)

    let asset = AVURLAsset(url: URL(filePath: plan.video))
    guard let videoTrack = try await asset.loadTracks(withMediaType: .video).first else { throw HelperError("The recording has no video") }

    let reader = try AVAssetReader(asset: asset)
    if let story = plan.story {
      // Only the part the story shows (it is read straight through: a cut is skipped, a sped
      // piece shows every few frames).
      let (from, to) = story.range
      reader.timeRange = CMTimeRange(start: cm(max(0, Int(from) - 2000)), end: cm(min(plan.durationMs, Int(to) + 100)))
    } else if let start = plan.startMs, let end = plan.endMs, start > 0 || end < plan.durationMs {
      // From a little before the start, so the first frame shown is the one on screen then.
      reader.timeRange = CMTimeRange(start: cm(max(0, start - 2000)), end: cm(end))
    }
    let videoOut = AVAssetReaderTrackOutput(track: videoTrack, outputSettings: [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
    ])
    videoOut.alwaysCopiesSampleData = false
    reader.add(videoOut)

    let writer = try AVAssetWriter(outputURL: outURL, fileType: .mp4)
    writer.shouldOptimizeForNetworkUse = true
    let hevc = plan.codec == "hevc"
    let pixels = Double(plan.width * plan.height) * Double(plan.fps)
    let bitRate = Int(min(18_000_000, max(1_500_000, pixels * (hevc ? 0.045 : 0.065))))
    var compression: [String: Any] = [
      AVVideoAverageBitRateKey: bitRate,
      AVVideoMaxKeyFrameIntervalDurationKey: 2,
      AVVideoExpectedSourceFrameRateKey: plan.fps,
      AVVideoAllowFrameReorderingKey: true,
    ]
    if !hevc { compression[AVVideoProfileLevelKey] = AVVideoProfileLevelH264HighAutoLevel }
    let videoIn = AVAssetWriterInput(mediaType: .video, outputSettings: [
      AVVideoCodecKey: hevc ? AVVideoCodecType.hevc : AVVideoCodecType.h264,
      AVVideoWidthKey: plan.width,
      AVVideoHeightKey: plan.height,
      AVVideoColorPropertiesKey: [
        AVVideoColorPrimariesKey: AVVideoColorPrimaries_ITU_R_709_2,
        AVVideoTransferFunctionKey: AVVideoTransferFunction_ITU_R_709_2,
        AVVideoYCbCrMatrixKey: AVVideoYCbCrMatrix_ITU_R_709_2,
      ],
      AVVideoCompressionPropertiesKey: compression,
    ])
    videoIn.expectsMediaDataInRealTime = false
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: videoIn, sourcePixelBufferAttributes: [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
      kCVPixelBufferWidthKey as String: plan.width,
      kCVPixelBufferHeightKey as String: plan.height,
      kCVPixelBufferIOSurfacePropertiesKey as String: [String: Any](),
    ])
    writer.add(videoIn)

    // Audio: the plan's file from `audioStartMs`, laid at the start of the output.
    var audioReader: AVAssetReader?
    var audioOut: AVAssetReaderAudioMixOutput?
    var audioIn: AVAssetWriterInput?
    if let audio = plan.audio, plan.audioLengthMs > 0 {
      let source = AVURLAsset(url: URL(filePath: audio))
      if let track = try await source.loadTracks(withMediaType: .audio).first {
        // Stereo when the source is (Studio's sound mix), mono for a recorded voice.
        let described = try? await track.load(.formatDescriptions).first
        let sourceChannels = described.flatMap { CMAudioFormatDescriptionGetStreamBasicDescription($0)?.pointee.mChannelsPerFrame } ?? 1
        let channels = sourceChannels >= 2 ? 2 : 1
        let composition = AVMutableComposition()
        if let slot = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
          if let story = plan.story, story.audioCut {
            // The recording's sound under a story: each piece played in real time, at its place;
            // silence under the rest.
            for (from, to, at) in story.voiced {
              let end = min(to, Double(plan.audioLengthMs))
              guard end > from else { continue }
              let range = CMTimeRange(start: cm(plan.audioStartMs + Int(from)), duration: cm(Int(end - from)))
              let gap = cm(Int(at)) - slot.timeRange.end
              if gap > .zero { slot.insertEmptyTimeRange(CMTimeRange(start: slot.timeRange.end, duration: gap)) }
              try slot.insertTimeRange(range, of: track, at: cm(Int(at)))
            }
            let length = cm(Int(story.lengthMs))
            if slot.timeRange.end < length {
              slot.insertEmptyTimeRange(CMTimeRange(start: slot.timeRange.end, duration: length - slot.timeRange.end))
            }
          } else {
            try slot.insertTimeRange(CMTimeRange(start: cm(plan.audioStartMs), duration: cm(plan.audioLengthMs)), of: track, at: .zero)
          }
          let reader = try AVAssetReader(asset: composition)
          let output = AVAssetReaderAudioMixOutput(audioTracks: composition.tracks(withMediaType: .audio), audioSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM,
            AVSampleRateKey: 48000,
            AVNumberOfChannelsKey: channels,
            AVLinearPCMBitDepthKey: 16,
            AVLinearPCMIsFloatKey: false,
            AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
          ])
          reader.add(output)
          let input = AVAssetWriterInput(mediaType: .audio, outputSettings: [
            AVFormatIDKey: kAudioFormatMPEG4AAC,
            AVSampleRateKey: 48000,
            AVNumberOfChannelsKey: channels,
            AVEncoderBitRateKey: channels == 2 ? 192_000 : 96000,
          ])
          input.expectsMediaDataInRealTime = false
          writer.add(input)
          (audioReader, audioOut, audioIn) = (reader, output, input)
        }
      }
    }

    guard reader.startReading() else { throw HelperError(reader.error?.localizedDescription ?? "Could not read the recording") }
    if let audioReader, !audioReader.startReading() { throw HelperError(audioReader.error?.localizedDescription ?? "Could not read the audio") }
    guard writer.startWriting() else { throw HelperError(writer.error?.localizedDescription ?? "Could not write the movie") }
    writer.startSession(atSourceTime: .zero)

    let frames = ExportFrames(plan: plan, reader: reader, output: videoOut, writerInput: videoIn, adaptor: adaptor)
    nonisolated(unsafe) let audioReaderBox = audioReader
    nonisolated(unsafe) let audioOutBox = audioOut
    nonisolated(unsafe) let audioInBox = audioIn

    await withTaskGroup(of: Void.self) { group in
      group.addTask {
        await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
          let queue = DispatchQueue(label: "export.video", qos: .userInitiated)
          videoIn.requestMediaDataWhenReady(on: queue) {
            frames.pump { done.resume() }
          }
        }
      }
      if let audioIn = audioInBox, let audioOut = audioOutBox {
        group.addTask {
          await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
            let queue = DispatchQueue(label: "export.audio", qos: .userInitiated)
            audioIn.requestMediaDataWhenReady(on: queue) {
              while audioIn.isReadyForMoreMediaData {
                guard let buffer = audioOut.copyNextSampleBuffer() else {
                  audioIn.markAsFinished()
                  done.resume()
                  return
                }
                if !audioIn.append(buffer) {
                  audioIn.markAsFinished()
                  done.resume()
                  return
                }
              }
            }
          }
        }
      }
    }
    _ = audioReaderBox
    if reader.status == .failed { writer.cancelWriting(); throw HelperError(reader.error?.localizedDescription ?? "Reading the recording failed") }
    await writer.finishWriting()
    guard writer.status == .completed else { throw HelperError(writer.error?.localizedDescription ?? "Writing the movie failed") }

    let written = try await AVURLAsset(url: outURL).load(.duration).seconds
    let expected = plan.story.map { $0.lengthMs / 1000 } ?? Double((plan.endMs ?? plan.durationMs) - (plan.startMs ?? 0)) / 1000
    guard abs(written - expected) < 0.25 else {
      try? FileManager.default.removeItem(at: outURL)
      throw HelperError(String(format: "The export is %.2f s long, the recording %.2f s", written, expected))
    }
    let bytes = (try? outURL.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
    emit(["done": ["durationMs": Int((written * 1000).rounded()), "bytes": bytes, "frames": frames.tick]])
  }
}
