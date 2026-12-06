// `scrawl-helper film PLAN.json`: a film Scrawl Studio made (src/studio/film.rs), rendered.
//
// The plan is a list of shots on the film's clock: clips (a recording already rendered in its
// Studio look, or part of a clip that was dropped in), pictures, cards of words and empty
// beats, plus captions over them and the music. The clips go on one composition track, in
// order; every other beat holds a plain frame of the look's colour, and Core Animation draws
// the cards, pictures and captions over the video. A before and now (`side`) puts its two halves
// beside each other: the before on the film's track, the now on a second one shown only then. The music is laid from its offset with its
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
  var sides: [FilmHalf] = []

  enum CodingKeys: String, CodingKey { case atMs, lengthMs, kind, file, fromMs, toMs, audio, text, set, fill, punch, sides }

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
    sides = try c.decodeIfPresent([FilmHalf].self, forKey: .sides) ?? []
  }
}

/// One side of a before and now: a clip played on its own clock, or a picture drawn over.
struct FilmHalf: Decodable {
  let file: String
  let fromMs: Int
  let toMs: Int
  let picture: Bool
  let label: String
}

/// A clip's video track, read once. It keeps its asset: a track whose asset is gone cannot be
/// inserted.
struct FilmSource {
  let asset: AVURLAsset
  let track: AVAssetTrack
  let durationMs: Int
  let natural: CGSize
  let preferred: CGAffineTransform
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
    var voice = composition.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid)
    let layer = AVMutableVideoCompositionLayerInstruction(assetTrack: video)
    // A before and now's second half: its own track, shown only while it is on.
    var nowTrack: AVMutableCompositionTrack?
    var nowLayer: AVMutableVideoCompositionLayerInstruction?
    /// Where each side shot's halves went, by its place among the shots, for the overlay.
    var sideRects: [Int: [CGRect]] = [:]

    /// Holds one frame of `track` (at `from`) over `ms` at `at`.
    func hold(_ track: AVAssetTrack, from: CMTime, at: Int, ms: Int, into: AVMutableCompositionTrack) throws {
      guard ms > 0 else { return }
      let one = CMTimeRange(start: from, duration: CMTime(value: 1, timescale: 30))
      try into.insertTimeRange(one, of: track, at: cm(at))
      into.scaleTimeRange(CMTimeRange(start: cm(at), duration: one.duration), toDuration: cm(ms))
    }

    /// Lays `fromMs..<toMs` of a clip over `ms` at `at`: in real time with its last frame held
    /// when shorter, sped through when longer, one frame held when there is nothing to play.
    func source(_ file: String) async throws -> FilmSource? {
      let asset = AVURLAsset(url: URL(filePath: file))
      guard let track = try await asset.loadTracks(withMediaType: .video).first else { return nil }
      // The picture's own end: the file can run a frame longer (its sound), and a range past
      // the track's end cannot be inserted.
      let range = try await track.load(.timeRange)
      let fileMs = Int((try await asset.load(.duration).seconds * 1000).rounded(.down))
      return FilmSource(
        asset: asset,
        track: track,
        durationMs: min(fileMs, Int((range.end.seconds * 1000).rounded(.down))),
        natural: try await track.load(.naturalSize),
        preferred: try await track.load(.preferredTransform)
      )
    }
    func lay(_ clip: FilmSource, fromMs: Int, toMs: Int, into: AVMutableCompositionTrack, at: Int, ms: Int) throws {
      let from = min(max(0, fromMs), max(0, clip.durationMs - 34))
      let available = max(0, min(toMs, clip.durationMs) - from)
      if available < 34 {
        try hold(clip.track, from: cm(from), at: at, ms: ms, into: into)
      } else if available > ms + 40 {
        try into.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(available)), of: clip.track, at: cm(at))
        into.scaleTimeRange(CMTimeRange(start: cm(at), duration: cm(available)), toDuration: cm(ms))
      } else {
        let played = min(available, ms)
        try into.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(played)), of: clip.track, at: cm(at))
        if ms > played {
          try hold(clip.track, from: cm(from + played - 34), at: at + played, ms: ms - played, into: into)
        }
      }
    }

    let shots = plan.shots.sorted { $0.atMs < $1.atMs }
    for (index, shot) in shots.enumerated() {
      let at = shot.atMs
      if shot.kind == "side", shot.sides.count == 2 {
        var sources: [FilmSource?] = []
        var sizes: [CGSize] = []
        for half in shot.sides {
          if half.picture {
            sources.append(nil)
            sizes.append(loadImage(half.file).map { CGSize(width: $0.width, height: $0.height) } ?? size)
          } else if let clip = try await source(half.file) {
            sources.append(clip)
            let shown = CGRect(origin: .zero, size: clip.natural).applying(clip.preferred)
            sizes.append(CGSize(width: abs(shown.width), height: abs(shown.height)))
          } else {
            sources.append(nil)
            sizes.append(size)
          }
        }
        let labelled = shot.sides.contains { !$0.label.isEmpty }
        // Words over a before and now get a place of their own below the two, never over what
        // changed; asked of every side shot, so a pair keeps one size from its start to its hold.
        let worded = plan.captions.contains { caption in
          shots.contains { $0.kind == "side" && caption.atMs < $0.atMs + $0.lengthMs && caption.atMs + caption.lengthMs > $0.atMs }
        }
        let short = min(size.width, size.height)
        let rects = halves(
          sizes[0], sizes[1], in: size,
          band: labelled ? short * 0.075 : 0,
          below: worded ? size.height * 0.07 + short * 0.115 : 0
        )
        sideRects[index] = rects
        // The before on the film's own track; a picture there is drawn over a plain frame.
        if let clip = sources[0] {
          try lay(clip, fromMs: shot.sides[0].fromMs, toMs: shot.sides[0].toMs, into: video, at: at, ms: shot.lengthMs)
          layer.setTransform(fit(natural: clip.natural, preferred: clip.preferred, in: rects[0]), at: cm(at))
        } else {
          try hold(baseTrack, from: baseFrame.start, at: at, ms: shot.lengthMs, into: video)
          layer.setTransform(.identity, at: cm(at))
        }
        if let clip = sources[1] {
          if nowTrack == nil, let track = composition.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid) {
            let instruction = AVMutableVideoCompositionLayerInstruction(assetTrack: track)
            // Hidden until the first before and now (one value a time: two at once is invalid).
            if at > 0 { instruction.setOpacity(0, at: .zero) }
            nowTrack = track
            nowLayer = instruction
          }
          if let nowTrack, let nowLayer {
            try lay(clip, fromMs: shot.sides[1].fromMs, toMs: shot.sides[1].toMs, into: nowTrack, at: at, ms: shot.lengthMs)
            nowLayer.setTransform(fit(natural: clip.natural, preferred: clip.preferred, in: rects[1]), at: cm(at))
            nowLayer.setOpacity(1, at: cm(at))
            // Off at its end, unless another before and now follows straight on (one value a time).
            let next = index + 1 < shots.count ? shots[index + 1] : nil
            if !(next?.kind == "side" && next.map { $0.atMs <= at + shot.lengthMs + 1 } == true) {
              nowLayer.setOpacity(0, at: cm(at + shot.lengthMs))
            }
          }
        }
        continue
      }
      guard shot.kind == "clip", let file = shot.file else {
        try hold(baseTrack, from: baseFrame.start, at: at, ms: shot.lengthMs, into: video)
        layer.setTransform(.identity, at: cm(at))
        continue
      }
      let asset = AVURLAsset(url: URL(filePath: file))
      guard let source = try await asset.loadTracks(withMediaType: .video).first else {
        try hold(baseTrack, from: baseFrame.start, at: at, ms: shot.lengthMs, into: video)
        layer.setTransform(.identity, at: cm(at))
        continue
      }
      let duration = min(
        Int((try await asset.load(.duration).seconds * 1000).rounded(.down)),
        Int((try await source.load(.timeRange).end.seconds * 1000).rounded(.down))
      )
      let natural = try await source.load(.naturalSize)
      let preferred = try await source.load(.preferredTransform)
      let from = min(max(0, shot.fromMs), max(0, duration - 34))
      let available = max(0, min(shot.toMs, duration) - from)
      if available < 34 {
        try hold(source, from: cm(from), at: at, ms: shot.lengthMs, into: video)
      } else if available > shot.lengthMs + 40 {
        // Sped through, without its sound.
        try video.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(available)), of: source, at: cm(at))
        video.scaleTimeRange(CMTimeRange(start: cm(at), duration: cm(available)), toDuration: cm(shot.lengthMs))
      } else {
        // In real time, then its last frame held to the end of the shot.
        let played = min(available, shot.lengthMs)
        try video.insertTimeRange(CMTimeRange(start: cm(from), duration: cm(played)), of: source, at: cm(at))
        if shot.lengthMs > played {
          try hold(source, from: cm(from + played - 34), at: at + played, ms: shot.lengthMs - played, into: video)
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
      try hold(baseTrack, from: baseFrame.start, at: reached, ms: plan.lengthMs - reached, into: video)
      layer.setTransform(.identity, at: cm(reached))
    }
    let total = cm(plan.lengthMs)
    // A silent film (no clip's sound, no music) keeps no sound track: an empty one stops the export.
    if let empty = voice, empty.segments.isEmpty {
      composition.removeTrack(empty)
      voice = nil
    }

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
    instruction.layerInstructions = [nowLayer, layer].compactMap { $0 }
    let videoComposition = AVMutableVideoComposition()
    videoComposition.renderSize = size
    videoComposition.frameDuration = CMTime(value: 1, timescale: CMTimeScale(max(1, plan.fps)))
    videoComposition.instructions = [instruction]
    videoComposition.animationTool = overlay(plan: plan, shots: shots, sides: sideRects, look: look, size: size)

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
      // The cause sits under AVFoundation's own words ("The operation could not be completed").
      let error = export.error as NSError?
      let under = (error?.userInfo[NSUnderlyingErrorKey] as? NSError).map { " (\($0.domain) \($0.code))" } ?? ""
      throw HelperError((error?.localizedDescription ?? "The film did not render") + under + (error.map { " [\($0.domain) \($0.code)]" } ?? ""))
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

  /// A clip fitted whole into `box` (top-down, as the composition counts).
  static func fit(natural: CGSize, preferred: CGAffineTransform, in box: CGRect) -> CGAffineTransform {
    let rect = CGRect(origin: .zero, size: natural).applying(preferred)
    let w = abs(rect.width), h = abs(rect.height)
    guard w > 0, h > 0 else { return .identity }
    let s = min(box.width / w, box.height / h)
    return preferred
      .concatenating(CGAffineTransform(translationX: -rect.minX, y: -rect.minY))
      .concatenating(CGAffineTransform(scaleX: s, y: s))
      .concatenating(CGAffineTransform(translationX: box.midX - w * s / 2, y: box.midY - h * s / 2))
  }

  /// Where a before and now go (top-down): side by side, or one above the other when that shows
  /// them larger (a tall screen goes across, a wide one down), each whole, the pair centred.
  /// `band` is kept above each for its label and `below` under the pair for the captions, so
  /// no words cover what changed.
  static func halves(_ a: CGSize, _ b: CGSize, in size: CGSize, band: CGFloat, below: CGFloat) -> [CGRect] {
    let short = min(size.width, size.height)
    let pad = short * 0.045, gap = short * 0.03
    let top = pad, height = size.height - pad - max(pad, below)
    func fitted(_ s: CGSize, _ box: CGSize) -> CGSize {
      let k = min(box.width / max(1, s.width), box.height / max(1, s.height))
      return CGSize(width: s.width * k, height: s.height * k)
    }
    let across = CGSize(width: (size.width - 2 * pad - gap) / 2, height: height - band)
    let down = CGSize(width: size.width - 2 * pad, height: (height - gap) / 2 - band)
    let a1 = fitted(a, across), b1 = fitted(b, across), a2 = fitted(a, down), b2 = fitted(b, down)
    if a1.width * a1.height + b1.width * b1.height >= a2.width * a2.height + b2.width * b2.height {
      let x = (size.width - a1.width - gap - b1.width) / 2
      let y = { (h: CGFloat) in top + (height - h - band) / 2 + band }
      return [
        CGRect(x: x, y: y(a1.height), width: a1.width, height: a1.height),
        CGRect(x: x + a1.width + gap, y: y(b1.height), width: b1.width, height: b1.height),
      ]
    }
    let y = top + (height - a2.height - gap - b2.height - 2 * band) / 2 + band
    return [
      CGRect(x: (size.width - a2.width) / 2, y: y, width: a2.width, height: a2.height),
      CGRect(x: (size.width - b2.width) / 2, y: y + a2.height + gap + band, width: b2.width, height: b2.height),
    ]
  }

  /// A side's label on a pill: the before dark and quiet, the now light, where the eye goes.
  static func labelLayer(_ text: String, now: Bool, short: CGFloat) -> CALayer? {
    let ink = now ? CGColor(gray: 0.08, alpha: 1) : CGColor(gray: 1, alpha: 1)
    guard !text.isEmpty, let words = textImage(text, size: short * 0.034, weight: .semibold, color: ink, maxWidth: short) else { return nil }
    let padX = short * 0.017, padY = short * 0.006
    let pill = CALayer()
    pill.frame = CGRect(x: 0, y: 0, width: CGFloat(words.width) + 2 * padX, height: CGFloat(words.height) + 2 * padY)
    pill.backgroundColor = now ? CGColor(gray: 1, alpha: 0.95) : CGColor(gray: 0, alpha: 0.62)
    pill.cornerRadius = pill.frame.height / 2
    let label = CALayer()
    label.frame = CGRect(x: padX, y: padY, width: CGFloat(words.width), height: CGFloat(words.height))
    label.contents = words
    pill.addSublayer(label)
    return pill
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

  static func overlay(plan: FilmPlan, shots: [FilmShot], sides: [Int: [CGRect]], look: Look, size: CGSize) -> AVVideoCompositionCoreAnimationTool {
    let parent = CALayer()
    parent.frame = CGRect(origin: .zero, size: size)
    let videoLayer = CALayer()
    videoLayer.frame = parent.frame
    parent.addSublayer(videoLayer)
    let total = max(1, plan.lengthMs)
    let short = min(size.width, size.height)

    for (index, shot) in shots.enumerated() where shot.kind != "clip" {
      if shot.kind == "side" {
        // A run of before and nows of the same two is one layer: pills that blink at a cut
        // between them would be read as a change.
        let same = { (other: FilmShot) in other.kind == "side" && other.sides.map(\.file) == shot.sides.map(\.file) }
        if index > 0, same(shots[index - 1]), shots[index - 1].atMs + shots[index - 1].lengthMs >= shot.atMs - 1 { continue }
        guard let rects = sides[index], rects.count == 2 else { continue }
        var to = shot.atMs + shot.lengthMs
        var k = index + 1
        while k < shots.count, same(shots[k]), shots[k].atMs <= to + 1 {
          to = shots[k].atMs + shots[k].lengthMs
          k += 1
        }
        let beat = CALayer()
        beat.frame = parent.bounds
        beat.opacity = 0
        beat.add(visible(from: shot.atMs, to: to, total: total, fps: plan.fps), forKey: "visible")
        parent.addSublayer(beat)
        // Core Animation counts up from the bottom, the composition down from the top.
        let flipped = rects.map { CGRect(x: $0.minX, y: size.height - $0.maxY, width: $0.width, height: $0.height) }
        let radius = short * 0.024
        // The look's colours around the two, with their corners rounded: a frame with two
        // windows the video shows through.
        let frame = CALayer()
        frame.frame = beat.bounds
        frame.contents = look.gradient(size)
        let windows = CGMutablePath()
        windows.addRect(beat.bounds)
        for rect in flipped {
          windows.addRoundedRect(in: rect, cornerWidth: radius, cornerHeight: radius)
        }
        let mask = CAShapeLayer()
        mask.frame = beat.bounds
        mask.path = windows
        mask.fillRule = .evenOdd
        frame.mask = mask
        beat.addSublayer(frame)
        for (n, half) in shot.sides.enumerated() {
          let rect = flipped[n]
          if half.picture, let image = loadImage(half.file) {
            let picture = CALayer()
            picture.frame = rect
            picture.contents = image
            picture.contentsGravity = .resizeAspect
            picture.cornerRadius = radius
            picture.masksToBounds = true
            beat.addSublayer(picture)
          }
          if let pill = labelLayer(half.label, now: n == 1, short: short) {
            pill.frame.origin = CGPoint(x: rect.midX - pill.frame.width / 2, y: rect.maxY + short * 0.014)
            beat.addSublayer(pill)
          }
        }
        continue
      }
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
