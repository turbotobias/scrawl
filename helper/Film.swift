// `scrawl-helper film PLAN.json`: a film Scrawl Studio made (src/studio/film.rs), rendered.
//
// The plan is a list of shots on the film's clock: clips (a recording already rendered in its
// Studio look, or part of a clip that was dropped in), pictures, cards of words and empty
// beats, plus captions over them and the music. The clips go on one composition track, in
// order; every other beat holds a plain frame of the look's colour, and Core Animation draws
// the cards, pictures and captions over the video. The music is laid from its offset with its
// dips under the voice and its fade, and the whole is exported to an .mp4. Progress is JSON
// lines (`{"progress": 0.4}`), then `{"done": {...}}`.

import AVFoundation
import AppKit
import CoreText
import QuartzCore

struct FilmPlan: Decodable {
  let out: String
  let width: Int
  let height: Int
  let fps: Int
  let lengthMs: Int
  let colors: [[Double]]
  let ink: [Double]
  let shots: [FilmShot]
  let captions: [FilmCaption]
  let music: FilmMusic?
}

struct FilmShot: Decodable {
  let atMs: Int
  let lengthMs: Int
  let kind: String
  var file: String?
  var fromMs: Int = 0
  var toMs: Int = 0
  var audio: Bool = false
  var text: String?
  var set: String?
  var fill: Bool = false
  var punch: Bool = false

  enum CodingKeys: String, CodingKey { case atMs, lengthMs, kind, file, fromMs, toMs, audio, text, set, fill, punch }

  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    atMs = try c.decode(Int.self, forKey: .atMs)
    lengthMs = try c.decode(Int.self, forKey: .lengthMs)
    kind = try c.decode(String.self, forKey: .kind)
    file = try c.decodeIfPresent(String.self, forKey: .file)
    fromMs = try c.decodeIfPresent(Int.self, forKey: .fromMs) ?? 0
    toMs = try c.decodeIfPresent(Int.self, forKey: .toMs) ?? 0
    audio = try c.decodeIfPresent(Bool.self, forKey: .audio) ?? false
    text = try c.decodeIfPresent(String.self, forKey: .text)
    set = try c.decodeIfPresent(String.self, forKey: .set)
    fill = try c.decodeIfPresent(Bool.self, forKey: .fill) ?? false
    punch = try c.decodeIfPresent(Bool.self, forKey: .punch) ?? false
  }
}

struct FilmCaption: Decodable {
  let atMs: Int
  let lengthMs: Int
  let text: String
}

struct FilmMusic: Decodable {
  let file: String
  let offsetMs: Int
  let gain: Double
  let duck: [[Int]]
  let fadeOutMs: Int
}

enum FilmRenderer {
  static func cm(_ ms: Int) -> CMTime { CMTime(value: CMTimeValue(ms), timescale: 1000) }
  static func sec(_ ms: Int) -> CFTimeInterval { CFTimeInterval(ms) / 1000 }

  static func run(plan url: URL) async throws {
    let plan = try JSONDecoder().decode(FilmPlan.self, from: Data(contentsOf: url))
    let size = CGSize(width: plan.width, height: plan.height)
    let outURL = URL(filePath: plan.out)
    try? FileManager.default.removeItem(at: outURL)
    let work = FileManager.default.temporaryDirectory.appending(path: "scrawl-film-\(ProcessInfo.processInfo.processIdentifier)-\(Int(Date().timeIntervalSince1970 * 1000))")
    try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: work) }

    let look = Look(plan: plan)
    // A plain frame of the look's colour, held under every beat that isn't a clip.
    let baseURL = work.appending(path: "base.mov")
    try await writeBase(to: baseURL, size: size, color: look.base)
    let base = AVURLAsset(url: baseURL)
    guard let baseTrack = try await base.loadTracks(withMediaType: .video).first else { throw HelperError("No base frame") }
    let baseFrame = CMTimeRange(start: .zero, duration: CMTime(value: 1, timescale: 30))

    let composition = AVMutableComposition()
    guard let video = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid) else {
      throw HelperError("No video track")
    }
    let voice = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
    let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: video)

    /// Holds one frame of `track` (at `from`) over `ms` at `at`.
    func hold(_ track: AVAssetTrack, from: CMTime, at: Int, ms: Int) throws {
      guard ms > 0 else { return }
      let one = CMTimeRange(start: from, duration: CMTime(value: 1, timescale: 30))
      try video.insertTimeRange(one, of: track, at: cm(at))
      video.scaleTimeRange(CMTimeRange(start: cm(at), duration: one.duration), toDuration: cm(ms))
    }

    let shots = plan.shots.sorted { $0.atMs < $1.atMs }
    for shot in shots {
      let at = shot.atMs
      guard shot.kind == "clip", let file = shot.file else {
        try hold(baseTrack, from: baseFrame.start, at: at, ms: shot.lengthMs)
        layer.setTransform(.identity, at: cm(at))
        continue
      }
      let asset = AVURLAsset(url: URL(filePath: file))
      guard let source = try await asset.loadTracks(withMediaType: .video).first else {
        try hold(baseTrack, from: baseFrame.start, at: at, ms: shot.lengthMs)
        layer.setTransform(.identity, at: cm(at))
        continue
      }
      let duration = Int((try await asset.load(.duration).seconds * 1000).rounded(.down))
      let natural = try await source.load(.naturalSize)
      let preferred = try await source.load(.preferredTransform)
      let from = min(max(0, shot.fromMs), max(0, duration - 34))
      let available = max(0, min(shot.toMs, duration) - from)
      if available < 34 {
        try hold(source, from: cm(from), at: at, ms: shot.lengthMs)
      } else if available > shot.lengthMs + 40 {
        // Sped through, without its sound.
        try video.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(available)), of: source, at: cm(at))
        video.scaleTimeRange(CMTimeRange(start: cm(at), duration: cm(available)), toDuration: cm(shot.lengthMs))
      } else {
        // In real time, then its last frame held to the end of the shot.
        let played = min(available, shot.lengthMs)
        try video.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(played)), of: source, at: cm(at))
        if shot.lengthMs > played {
          try hold(source, from: cm(from + played - 34), at: at + played, ms: shot.lengthMs - played)
        }
        if shot.audio, let voice, let sound = try await asset.loadTracks(withMediaType: .audio).first {
          try? voice.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(played)), of: sound, at: cm(at))
        }
      }
      let placed = fit(natural: natural, preferred: preferred, into: size, fill: shot.fill)
      if shot.punch {
        // Arrives a little large and settles: the break's punch.
        let big = placed.concatenating(scaleAboutCenter(1.12, size: size))
        layer.setTransformRamp(fromStart: big, toEnd: placed, timeRange: CMTimeRange(start: cm(at), duration: cm(min(400, shot.lengthMs))))
        layer.setTransform(placed, at: cm(at + min(400, shot.lengthMs)))
      } else {
        layer.setTransform(placed, at: cm(at))
      }
    }
    // Anything the shots don't reach holds the look.
    let reached = shots.map { $0.atMs + $0.lengthMs }.max() ?? 0
    if reached < plan.lengthMs {
      try hold(baseTrack, from: baseFrame.start, at: reached, ms: plan.lengthMs - reached)
      layer.setTransform(.identity, at: cm(reached))
    }
    let total = cm(plan.lengthMs)

    // The music, laid from its offset, dipping under the voice and fading at the end.
    var mixes: [AVMutableAudioMixInputParameters] = []
    if let music = plan.music, let track = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) {
      let asset = AVURLAsset(url: URL(filePath: music.file))
      if let sound = try await asset.loadTracks(withMediaType: .audio).first {
        let duration = Int((try await asset.load(.duration).seconds * 1000).rounded(.down))
        let length = min(plan.lengthMs, duration - music.offsetMs)
        if length > 0 {
          try track.insertTimeRange(CMTimeRange(start: cm(music.offsetMs), duration: cm(length)), of: sound, at: .zero)
          let params = AVMutableAudioMixInputParameters(track: track)
          applyVolume(params, music: music, length: length)
          mixes.append(params)
        }
      }
    }
    if let voice {
      let params = AVMutableAudioMixInputParameters(track: voice)
      params.setVolume(1, at: .zero)
      mixes.append(params)
    }

    let instruction = AVMutableVideoCompositionInstruction()
    instruction.timeRange = CMTimeRange(start: .zero, duration: total)
    instruction.backgroundColor = look.base
    instruction.layerInstructions = [layer]
    let videoComposition = AVMutableVideoComposition()
    videoComposition.renderSize = size
    videoComposition.frameDuration = CMTime(value: 1, timescale: CMTimeScale(max(1, plan.fps)))
    videoComposition.instructions = [instruction]
    videoComposition.animationTool = overlay(plan: plan, shots: shots, look: look, size: size)

    guard let export = AVAssetExportSession(asset: composition, presetName: AVAssetExportPresetHighestQuality) else {
      throw HelperError("Could not start the export")
    }
    export.outputURL = outURL
    export.outputFileType = .mp4
    export.shouldOptimizeForNetworkUse = true
    export.videoComposition = videoComposition
    export.timeRange = CMTimeRange(start: .zero, duration: total)
    if !mixes.isEmpty {
      let mix = AVMutableAudioMix()
      mix.inputParameters = mixes
      export.audioMix = mix
    }
    let ticker = Task {
      while !Task.isCancelled {
        emit(["progress": Double(export.progress)])
        try? await Task.sleep(for: .milliseconds(250))
      }
    }
    await withCheckedContinuation { (done: CheckedContinuation<Void, Never>) in
      export.exportAsynchronously { done.resume() }
    }
    ticker.cancel()
    if export.status != .completed {
      throw HelperError(export.error?.localizedDescription ?? "The film did not render")
    }
    let bytes = (try? FileManager.default.attributesOfItem(atPath: outURL.path)[.size] as? Int) ?? 0
    emit(["progress": 1.0])
    emit(["done": ["durationMs": plan.lengthMs, "bytes": bytes]])
  }

  /// The music's gain over time as consecutive ramps: in, dips of 0.35× around each spoken
  /// stretch, out at the end.
  static func applyVolume(_ params: AVMutableAudioMixInputParameters, music: FilmMusic, length: Int) {
    let g = Float(music.gain)
    var points: [(Int, Float)] = [(0, g)]
    let fadeAt = music.fadeOutMs > 0 ? max(0, length - music.fadeOutMs) : length
    var spans: [[Int]] = []
    for span in music.duck.sorted(by: { $0[0] < $1[0] }) where span.count == 2 {
      let a = max(0, span[0] - 200), b = min(fadeAt, span[1] + 300)
      guard b > a else { continue }
      if let last = spans.last, a <= last[1] { spans[spans.count - 1][1] = max(last[1], b) } else { spans.append([a, b]) }
    }
    for span in spans {
      points.append((span[0], g))
      points.append((min(span[0] + 200, span[1]), g * 0.35))
      points.append((max(span[1] - 300, span[0] + 200), g * 0.35))
      points.append((span[1], g))
    }
    if music.fadeOutMs > 0 {
      points.append((fadeAt, g))
      points.append((length, 0))
    }
    params.setVolume(g, at: .zero)
    for (a, b) in zip(points, points.dropFirst()) where b.0 > a.0 {
      params.setVolumeRamp(fromStartVolume: a.1, toEndVolume: b.1, timeRange: CMTimeRange(start: cm(a.0), duration: cm(b.0 - a.0)))
    }
  }

  /// A clip placed in the frame: fitted with a margin on the look, or filling it.
  static func fit(natural: CGSize, preferred: CGAffineTransform, into size: CGSize, fill: Bool) -> CGAffineTransform {
    let rect = CGRect(origin: .zero, size: natural).applying(preferred)
    let w = abs(rect.width), h = abs(rect.height)
    guard w > 0, h > 0 else { return .identity }
    let exact = abs(w / h - size.width / size.height) < 0.01
    let margin: CGFloat = fill || exact ? 1 : 0.9
    let s = fill ? max(size.width / w, size.height / h) : min(size.width * margin / w, size.height * margin / h)
    return preferred
      .concatenating(CGAffineTransform(translationX: -rect.minX, y: -rect.minY))
      .concatenating(CGAffineTransform(scaleX: s, y: s))
      .concatenating(CGAffineTransform(translationX: (size.width - w * s) / 2, y: (size.height - h * s) / 2))
  }

  static func scaleAboutCenter(_ s: CGFloat, size: CGSize) -> CGAffineTransform {
    CGAffineTransform(translationX: -size.width / 2, y: -size.height / 2)
      .concatenating(CGAffineTransform(scaleX: s, y: s))
      .concatenating(CGAffineTransform(translationX: size.width / 2, y: size.height / 2))
  }

  /// One second of a single colour, the size of the film.
  static func writeBase(to url: URL, size: CGSize, color: CGColor) async throws {
    let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
    let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
      AVVideoCodecKey: AVVideoCodecType.h264,
      AVVideoWidthKey: Int(size.width),
      AVVideoHeightKey: Int(size.height),
    ])
    let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: [
      kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA,
      kCVPixelBufferWidthKey as String: Int(size.width),
      kCVPixelBufferHeightKey as String: Int(size.height),
    ])
    writer.add(input)
    writer.startWriting()
    writer.startSession(atSourceTime: .zero)
    var buffer: CVPixelBuffer?
    CVPixelBufferCreate(nil, Int(size.width), Int(size.height), kCVPixelFormatType_32BGRA, nil, &buffer)
    guard let buffer else { throw HelperError("No frame buffer") }
    CVPixelBufferLockBaseAddress(buffer, [])
    if let context = CGContext(
      data: CVPixelBufferGetBaseAddress(buffer), width: Int(size.width), height: Int(size.height),
      bitsPerComponent: 8, bytesPerRow: CVPixelBufferGetBytesPerRow(buffer),
      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
    ) {
      context.setFillColor(color)
      context.fill(CGRect(origin: .zero, size: size))
    }
    CVPixelBufferUnlockBaseAddress(buffer, [])
    for frame in 0..<30 {
      while !input.isReadyForMoreMediaData { try await Task.sleep(for: .milliseconds(5)) }
      adaptor.append(buffer, withPresentationTime: CMTime(value: CMTimeValue(frame), timescale: 30))
    }
    input.markAsFinished()
    await writer.finishWriting()
    if writer.status != .completed { throw HelperError(writer.error?.localizedDescription ?? "No base frame") }
  }

  // MARK: - What Core Animation draws over the video

  static func overlay(plan: FilmPlan, shots: [FilmShot], look: Look, size: CGSize) -> AVVideoCompositionCoreAnimationTool {
    let parent = CALayer()
    parent.frame = CGRect(origin: .zero, size: size)
    let videoLayer = CALayer()
    videoLayer.frame = parent.frame
    parent.addSublayer(videoLayer)
    let total = max(1, plan.lengthMs)
    let short = min(size.width, size.height)

    for shot in shots where shot.kind != "clip" {
      let beat = CALayer()
      beat.frame = parent.bounds
      beat.opacity = 0
      beat.add(visible(from: shot.atMs, to: shot.atMs + shot.lengthMs, total: total, fps: plan.fps), forKey: "visible")
      parent.addSublayer(beat)
      let turned = shot.set == "break"
      let background = CALayer()
      background.frame = beat.bounds
      background.contents = turned ? look.turned(size) : look.gradient(size)
      beat.addSublayer(background)

      if shot.kind == "picture", let file = shot.file, let image = loadImage(file) {
        let picture = pictureLayer(image, in: size, fill: shot.fill, short: short)
        beat.addSublayer(picture)
        // A slow push while it is on: four percent over the beat.
        let push = CABasicAnimation(keyPath: "transform.scale")
        push.fromValue = shot.punch ? 1.10 : 1.0
        push.toValue = shot.punch ? 1.0 : 1.04
        push.duration = shot.punch ? 0.4 : sec(shot.lengthMs)
        push.timingFunction = CAMediaTimingFunction(name: shot.punch ? .easeOut : .linear)
        push.beginTime = begin(shot.atMs)
        push.fillMode = .both
        push.isRemovedOnCompletion = false
        picture.add(push, forKey: "push")
        if let title = shot.text {
          // Dark from the bottom to past the middle, so the title reads on any picture.
          let scrim = CAGradientLayer()
          scrim.frame = beat.bounds
          scrim.colors = [CGColor(gray: 0, alpha: 0.82), CGColor(gray: 0, alpha: 0.55), CGColor(gray: 0, alpha: 0)]
          scrim.locations = [0, 0.38, 0.72]
          scrim.startPoint = CGPoint(x: 0.5, y: 0)
          scrim.endPoint = CGPoint(x: 0.5, y: 1)
          beat.addSublayer(scrim)
          beat.addSublayer(words(title, set: "title", look: look, size: size, at: shot.atMs, onPicture: true))
        }
      } else if shot.kind == "card", let text = shot.text {
        let w = words(text, set: shot.set ?? "line", look: look, size: size, at: shot.atMs, onPicture: false)
        beat.addSublayer(w)
        if shot.punch {
          let punch = CABasicAnimation(keyPath: "transform.scale")
          punch.fromValue = 1.18
          punch.toValue = 1.0
          punch.duration = 0.35
          punch.timingFunction = CAMediaTimingFunction(name: .easeOut)
          punch.beginTime = begin(shot.atMs)
          punch.fillMode = .both
          punch.isRemovedOnCompletion = false
          w.add(punch, forKey: "punch")
        }
      }
    }

    for caption in plan.captions {
      guard let image = captionImage(caption.text, look: look, short: short, maxWidth: size.width * 0.84) else { continue }
      let layer = CALayer()
      let w = CGFloat(image.width), h = CGFloat(image.height)
      layer.frame = CGRect(x: (size.width - w) / 2, y: size.height * 0.07, width: w, height: h)
      layer.contents = image
      layer.opacity = 0
      layer.add(visible(from: caption.atMs, to: caption.atMs + caption.lengthMs, total: total, fps: plan.fps, fadeMs: 160), forKey: "visible")
      parent.addSublayer(layer)
    }
    return AVVideoCompositionCoreAnimationTool(postProcessingAsVideoLayer: videoLayer, in: parent)
  }

  /// Core Animation's time for film ms (0 has its own constant: a 0 begin time means now).
  static func begin(_ ms: Int) -> CFTimeInterval {
    ms <= 0 ? AVCoreAnimationBeginTimeAtZero : sec(ms)
  }

  /// Opacity on over `from..<to` (with a fade of `fadeMs`, else a single frame), off elsewhere.
  static func visible(from: Int, to: Int, total: Int, fps: Int, fadeMs: Int = 0) -> CAKeyframeAnimation {
    let edge = Double(max(fadeMs, 1000 / max(1, fps) / 2))
    let t = { (ms: Double) -> NSNumber in NSNumber(value: min(1, max(0, ms / Double(total)))) }
    let a = Double(from), b = Double(to)
    let animation = CAKeyframeAnimation(keyPath: "opacity")
    animation.values = [0, 0, 1, 1, 0, 0]
    animation.keyTimes = [0, t(a), t(min(b, a + edge)), t(max(a, b - edge)), t(b), 1]
    animation.duration = sec(total)
    animation.beginTime = AVCoreAnimationBeginTimeAtZero
    animation.fillMode = .both
    animation.isRemovedOnCompletion = false
    return animation
  }

  static func loadImage(_ path: String) -> CGImage? {
    guard let source = CGImageSourceCreateWithURL(URL(filePath: path) as CFURL, nil) else { return nil }
    return CGImageSourceCreateImageAtIndex(source, 0, [kCGImageSourceShouldCacheImmediately: true] as CFDictionary)
  }

  /// A picture framed on the look (rounded, a soft shadow), or filling the frame.
  static func pictureLayer(_ image: CGImage, in size: CGSize, fill: Bool, short: CGFloat) -> CALayer {
    let iw = CGFloat(image.width), ih = CGFloat(image.height)
    let holder = CALayer()
    holder.frame = CGRect(origin: .zero, size: size)
    if fill {
      let s = max(size.width / iw, size.height / ih)
      let content = CALayer()
      content.frame = CGRect(x: (size.width - iw * s) / 2, y: (size.height - ih * s) / 2, width: iw * s, height: ih * s)
      content.contents = image
      holder.addSublayer(content)
      holder.masksToBounds = true
      return holder
    }
    let s = min(size.width * 0.86 / iw, size.height * 0.86 / ih)
    let frame = CGRect(x: (size.width - iw * s) / 2, y: (size.height - ih * s) / 2, width: iw * s, height: ih * s)
    let radius = short * 0.018
    let shadow = CALayer()
    shadow.frame = frame
    shadow.shadowPath = CGPath(roundedRect: CGRect(origin: .zero, size: frame.size), cornerWidth: radius, cornerHeight: radius, transform: nil)
    shadow.shadowColor = CGColor(gray: 0, alpha: 1)
    shadow.shadowOpacity = 0.35
    shadow.shadowRadius = short * 0.025
    shadow.shadowOffset = CGSize(width: 0, height: -short * 0.01)
    holder.addSublayer(shadow)
    let content = CALayer()
    content.frame = frame
    content.contents = image
    content.cornerRadius = radius
    content.masksToBounds = true
    holder.addSublayer(content)
    return holder
  }

  /// Words set on a card (or over a picture), arriving: a fade and a short rise.
  static func words(_ text: String, set: String, look: Look, size: CGSize, at: Int, onPicture: Bool) -> CALayer {
    let short = min(size.width, size.height)
    // Sizes as a share of the frame's short edge: a card is read from across a room.
    let (scale, weight): (CGFloat, NSFont.Weight) = switch set {
    case "title": (onPicture ? 0.095 : 0.11, .bold)
    case "break": (0.14, .heavy)
    case "ask": (0.08, .bold)
    case "name": (0.12, .heavy)
    default: (0.09, .bold)
    }
    let ink = set == "break" ? look.turnedInk : (onPicture ? CGColor(gray: 1, alpha: 1) : look.ink)
    let holder = CALayer()
    holder.frame = CGRect(origin: .zero, size: size)
    guard let image = textImage(text, size: short * scale, weight: weight, color: ink, maxWidth: size.width * 0.82) else { return holder }
    let w = CGFloat(image.width), h = CGFloat(image.height)
    let layer = CALayer()
    // Over a picture the title sits in the lower third, on the scrim; on a card, in the middle.
    let y = onPicture ? size.height * 0.16 : (size.height - h) / 2
    layer.frame = CGRect(x: (size.width - w) / 2, y: y, width: w, height: h)
    layer.contents = image
    holder.addSublayer(layer)
    let fade = CABasicAnimation(keyPath: "opacity")
    fade.fromValue = 0
    fade.toValue = 1
    let rise = CABasicAnimation(keyPath: "position.y")
    rise.fromValue = layer.position.y - short * 0.025
    rise.toValue = layer.position.y
    for animation in [fade, rise] {
      animation.duration = 0.28
      animation.beginTime = begin(at)
      animation.timingFunction = CAMediaTimingFunction(controlPoints: 0.2, 0.8, 0.2, 1)
      animation.fillMode = .both
      animation.isRemovedOnCompletion = false
      layer.add(animation, forKey: animation.keyPath)
    }
    return holder
  }

  /// Text drawn centred, wrapped at `maxWidth`, as an image its own size.
  static func textImage(_ text: String, size: CGFloat, weight: NSFont.Weight, color: CGColor, maxWidth: CGFloat) -> CGImage? {
    let paragraph = NSMutableParagraphStyle()
    paragraph.alignment = .center
    paragraph.lineBreakMode = .byWordWrapping
    paragraph.lineHeightMultiple = 0.95
    let font = NSFont.systemFont(ofSize: size, weight: weight)
    let attributed = NSAttributedString(string: text, attributes: [
      .font: font,
      .foregroundColor: NSColor(cgColor: color) ?? .white,
      .paragraphStyle: paragraph,
      .kern: -size * 0.012,
    ])
    let bounds = attributed.boundingRect(with: CGSize(width: maxWidth, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin, .usesFontLeading])
    let w = Int(ceil(min(maxWidth, bounds.width))) + 4
    let h = Int(ceil(bounds.height)) + 4
    return draw(width: w, height: h) { _ in
      attributed.draw(with: CGRect(x: 2, y: 2, width: CGFloat(w - 4), height: CGFloat(h - 4)), options: [.usesLineFragmentOrigin, .usesFontLeading])
    }
  }

  /// A caption on a soft dark pill.
  static func captionImage(_ text: String, look: Look, short: CGFloat, maxWidth: CGFloat) -> CGImage? {
    let pad = short * 0.022
    guard let words = textImage(text, size: short * 0.05, weight: .semibold, color: CGColor(gray: 1, alpha: 1), maxWidth: maxWidth - 2 * pad) else { return nil }
    let w = words.width + Int(2 * pad), h = words.height + Int(1.4 * pad)
    return draw(width: w, height: h) { context in
      let r = min(CGFloat(h) / 2, short * 0.03)
      context.addPath(CGPath(roundedRect: CGRect(x: 0, y: 0, width: w, height: h), cornerWidth: r, cornerHeight: r, transform: nil))
      context.setFillColor(CGColor(gray: 0, alpha: 0.62))
      context.fillPath()
      context.draw(words, in: CGRect(x: pad, y: 0.7 * pad, width: CGFloat(words.width), height: CGFloat(words.height)))
    }
  }

  static func draw(width: Int, height: Int, _ body: (CGContext) -> Void) -> CGImage? {
    guard width > 0, height > 0, let context = CGContext(
      data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else { return nil }
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: false)
    body(context)
    NSGraphicsContext.restoreGraphicsState()
    return context.makeImage()
  }
}

/// The look's colours.
struct Look {
  let colors: [CGColor]
  let ink: CGColor
  var base: CGColor { colors[0] }
  /// The break's words: the look's dark colour on its ink.
  var turnedInk: CGColor { colors[0] }

  init(plan: FilmPlan) {
    let color = { (c: [Double]) -> CGColor in
      CGColor(srgbRed: c.count > 0 ? c[0] : 0, green: c.count > 1 ? c[1] : 0, blue: c.count > 2 ? c[2] : 0, alpha: 1)
    }
    let given = plan.colors.map(color)
    colors = given.count >= 2 ? given : [CGColor(gray: 0.1, alpha: 1), CGColor(gray: 0.25, alpha: 1)]
    ink = color(plan.ink)
  }

  /// The two colours from the top left to the bottom right.
  func gradient(_ size: CGSize) -> CGImage? {
    FilmRenderer.draw(width: Int(size.width), height: Int(size.height)) { context in
      guard let gradient = CGGradient(colorsSpace: CGColorSpace(name: CGColorSpace.sRGB), colors: colors as CFArray, locations: [0, 1]) else { return }
      context.drawLinearGradient(gradient, start: CGPoint(x: 0, y: size.height), end: CGPoint(x: size.width, y: 0), options: [.drawsBeforeStartLocation, .drawsAfterEndLocation])
    }
  }

  /// The colours turned over: the ink as the ground.
  func turned(_ size: CGSize) -> CGImage? {
    FilmRenderer.draw(width: Int(size.width), height: Int(size.height)) { context in
      context.setFillColor(ink)
      context.fill(CGRect(origin: .zero, size: size))
    }
  }
}
