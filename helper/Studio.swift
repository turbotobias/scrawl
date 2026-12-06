@preconcurrency import AVFoundation
import AppKit
import CoreImage
import SwiftUI
import UniformTypeIdentifiers

// `scrawl-helper studio [--render FILE.png [--at MS]]`: the Studio editor.
//
// Scrawl (`src/studio/editor.rs`) decides everything and sends it as JSON lines on stdin: first
// `{"init": {...}, "state": {...}}`, then a `{"state": ...}` after every change, and
// `{"export": {"progress" | "done" | "error"}}` while exporting. The state carries the render plan
// (the same one an export renders), the zooms on the timeline, the settings and the trim. This
// window plays the recording through that plan (`PlanRenderer`, as AVPlayer's video composition)
// and sends each change back as one `{"op": ...}` line: `settings`, `zoom`, `addZoom`,
// `removeZoom`, `resetZoom`, `trim`, `resetAll`, `undo`, `redo`, `export`, and for the 3D
// environment (StudioEnvironment.swift) `preset`, `savePreset`, `deletePreset`, `describe`, and for the
// sound (StudioSound.swift) `soundPreset`, `saveSoundPreset`, `deleteSoundPreset`, `describeSound`,
// `reference`, `matchReference`, `addSound`, `editSound`, `removeSound`. The preview plays the video
// with the sound's mix once Scrawl has made it (`soundReady`). With `--render` it draws the window
// with the frame at `--at` to a PNG and exits, for checking the layout.

// MARK: - What Scrawl sends

struct StudioPointerStyle: Codable, Equatable {
  var show = true
  var size = 1.5
  var smoothing = 0.5
  var hideWhenIdle = true
  var clickEffect = true
}

struct StudioBackground: Codable, Equatable {
  var padding = 0.06
  var radius = 0.014
  var shadow = true
  var wallpaper = "dusk"
}

struct StudioOutput: Codable, Equatable {
  var aspect = "source"
  var shortEdge = 1080
  var fps = 60
}

struct StudioSettings: Codable, Equatable {
  var zoom = 1.8
  var smoothness = 0.9
  var follow = "ahead"
  var deadZone = 0.22
  var anticipation = 0.3
  var hold = 2.5
  var autoZoom = true
  var zoomOutOnScroll = true
  var cursor = StudioPointerStyle()
  var background = StudioBackground()
  var output = StudioOutput()
  /// Kept as Scrawl sent it; the Environment section changes it by path.
  var environment: JSONValue = .object([:])
  /// Likewise for the Sound section.
  var sound: JSONValue = .object([:])
}

struct StudioZoom: Decodable, Equatable {
  var start: Double
  var end: Double
  var scale: Double
  var center: [Double]
  var anchor: Double?
  var manual: Bool
}

struct StudioDocument: Decodable {
  var settings: StudioSettings
  var trim: [Double]?
  /// Audio files laid on the timeline, kept whole.
  var sounds: [JSONValue]?
  /// The story cut from the recording (src/studio/story.rs).
  var story: StudioStory?
}

/// A story's shape: its beats in story time, and its pieces.
struct StudioStory: Decodable, Equatable {
  struct Beat: Decodable, Equatable {
    var kind: String
    var fromMs: Double
    var toMs: Double
  }

  struct Segment: Decodable, Equatable {
    var fromMs: Double
    var toMs: Double
    var lengthMs: Double
  }

  var segments: [Segment]
  var beats: [Beat]
}

struct StudioState: Decodable {
  var doc: StudioDocument
  var plan: ExportPlan
  var timeline: [StudioZoom]
  var canUndo: Bool
  var canRedo: Bool
  var readingLayout: Bool?
  var presets: [StudioPreset]?
  /// The preset the environment is, if it is one.
  var preset: String?
  /// The sound's plan for the lane and its mix; none when the recording plays as it was.
  var sound: StudioSoundState?
  var soundPresets: [StudioSoundPreset]?
  var soundPreset: String?
  var reference: StudioReference?
}

struct StudioEvent: Hashable {
  var t: Double
  var kind: String
}

struct StudioWords: Hashable {
  var t0: Double
  var t1: Double
  var text: String
}

struct StudioWallpaper: Hashable {
  var name: String
  var colors: [[Double]]

  var gradient: LinearGradient {
    func color(_ c: [Double]) -> Color { Color(red: c[0], green: c[1], blue: c[2]) }
    return LinearGradient(colors: colors.map(color), startPoint: .topLeading, endPoint: .bottomTrailing)
  }
}

/// The plan renderer AVPlayer's compositor reads, swapped whenever Scrawl sends a new plan.
final class RenderBox: @unchecked Sendable {
  private let lock = NSLock()
  private var renderer: PlanRenderer?
  let context = CIContext(options: [.cacheIntermediates: false])

  func set(_ renderer: PlanRenderer?) {
    lock.lock()
    self.renderer = renderer
    lock.unlock()
  }

  func get() -> PlanRenderer? {
    lock.lock()
    defer { lock.unlock() }
    return renderer
  }
}

enum StudioExport: Equatable {
  case idle
  case running(Double)
  case done(String)
  case failed(String)
}

// MARK: - Model

@MainActor
final class StudioModel: ObservableObject {
  @Published var title = ""
  @Published var duration: Double = 1
  @Published var hasPointer = false
  @Published var events: [StudioEvent] = []
  @Published var words: [StudioWords] = []
  @Published var wallpapers: [StudioWallpaper] = []
  @Published var settings = StudioSettings() {
    didSet { if !quiet, settings != oldValue { sendSettings() } }
  }
  @Published var timeline: [StudioZoom] = []
  @Published var trimStart: Double = 0
  @Published var trimEnd: Double = 1
  @Published var canUndo = false
  @Published var canRedo = false
  /// The camera is planned without the screen's layout until it's read.
  @Published var readingLayout = false
  @Published var selected: Int?
  @Published var playhead: Double = 0
  @Published var playing = false
  @Published var exportState = StudioExport.idle
  @Published var still: NSImage?
  @Published var error: String?
  @Published var outputSize = CGSize(width: 16, height: 9)
  @Published var envProps: [StudioEnvProp] = []
  @Published var presets: [StudioPreset] = []
  @Published var preset: String?
  /// A description is being read (the on-device model can take a few seconds).
  @Published var describing = false
  @Published var described: StudioDescribed?
  @Published var soundProps: [StudioEnvProp] = []
  @Published var sound: StudioSoundState?
  @Published var soundPresets: [StudioSoundPreset] = []
  @Published var soundPreset: String?
  @Published var reference: StudioReference?
  @Published var clips: [JSONValue] = []
  @Published var selectedClip: Int?
  @Published var soundTask: StudioSoundTask?
  /// Skies and surfaces being fetched (`lookTask`), by id ("own": your sky being read).
  @Published var fetchingLooks: Set<String> = []
  @Published var soundError: String?
  @Published var describingSound = false
  @Published var describedSound: StudioDescribed?
  /// The story the video plays (none: the whole recording).
  @Published var story: StudioStory?
  /// Its clock, for the player and the timeline.
  @Published var storyCut: ExportPlan.Story?
  /// A story is being made (reading the video's motion takes a few seconds the first time).
  @Published var makingStory = false

  var send: ([String: Any]) -> Void = { emit($0) }
  let box = RenderBox()
  let player = AVPlayer()
  private var asset: AVURLAsset?
  /// What the player plays: the recording, or the recording's video with the sound's mix.
  private var playerAsset: AVAsset?
  /// The mix playing, none: the recording's own audio.
  private var mixURL: URL?
  /// The story's cut the player plays, none: the recording as it was.
  private var playingCut: [[Double]]?
  private var clipQueued: Set<Int> = []
  /// Off for `--render`: a still needs no sound.
  var playsMix = true
  private var composition: AVVideoComposition?
  private var renderSize = CGSize.zero
  private var plan: ExportPlan?
  private var quiet = false
  private var inFlight = 0
  private var lastSettingsSent = Date.distantPast
  private var settingsQueued = false
  private var timeObserver: Any?

  var previewAspect: CGFloat { outputSize.width / max(1, outputSize.height) }

  /// How long the timeline is: the story, or the whole recording.
  var span: Double { storyCut?.lengthMs ?? duration }
  /// Where playing starts and stops.
  var playStart: Double { storyCut == nil ? trimStart : 0 }
  var playEnd: Double { storyCut == nil ? trimEnd : span }

  /// Where video time `v` is on the timeline: itself, or its place in the story (none: cut).
  func onTimeline(_ v: Double) -> Double? {
    guard let story else { return v }
    var at = 0.0
    for s in story.segments {
      if s.toMs > s.fromMs, v >= s.fromMs, v <= s.toMs {
        return at + (v - s.fromMs) / (s.toMs - s.fromMs) * s.lengthMs
      }
      at += s.lengthMs
    }
    return nil
  }

  func makeStory() {
    guard !makingStory else { return }
    makingStory = true
    request("makeStory")
  }

  /// The first line: what the window shows before anything changes.
  func load(_ line: String) {
    guard let data = line.data(using: .utf8),
          let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    else { return }
    if let initial = object["init"] as? [String: Any] {
      title = initial["title"] as? String ?? ""
      duration = max(1, (initial["durationMs"] as? Double) ?? 1)
      hasPointer = initial["hasPointer"] as? Bool ?? false
      events = (initial["events"] as? [[Any]] ?? []).compactMap { row in
        guard row.count >= 2, let t = row[0] as? Double, let kind = row[1] as? String else { return nil }
        return StudioEvent(t: t, kind: kind)
      }
      words = (initial["words"] as? [[Any]] ?? []).compactMap { row in
        guard row.count >= 3, let t0 = row[0] as? Double, let t1 = row[1] as? Double, let text = row[2] as? String else { return nil }
        return StudioWords(t0: t0, t1: t1, text: text)
      }
      wallpapers = (initial["wallpapers"] as? [[String: Any]] ?? []).compactMap { w in
        guard let name = w["name"] as? String, let colors = w["colors"] as? [[Double]] else { return nil }
        return StudioWallpaper(name: name, colors: colors)
      }
      envProps = (initial["environment"] as? [[String: Any]] ?? []).compactMap(StudioEnvProp.init)
      soundProps = (initial["sound"] as? [[String: Any]] ?? []).compactMap(StudioEnvProp.init)
      trimEnd = duration
    }
    if let state = object["state"] {
      inFlight = 1
      receive(state: state)
    }
  }

  /// A line after the first.
  func receive(line: String) {
    guard let data = line.data(using: .utf8),
          let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
    else { return }
    if let state = object["state"] { receive(state: state) }
    if let described = object["described"] as? [String: Any] {
      if (described["what"] as? String) == "sound" { receiveDescribedSound(described) } else { receiveDescribed(described) }
    }
    receiveSound(object)
    if let state = object["layoutState"] {
      // Sent unasked, so it answers no change in flight.
      inFlight += 1
      receive(state: state)
    }
    if let export = object["export"] as? [String: Any] {
      if let progress = export["progress"] as? Double {
        exportState = .running(progress)
      } else if let done = export["done"] as? String {
        exportState = .done(done)
      } else if let error = export["error"] as? String {
        exportState = .failed(error)
      }
    }
    if let task = object["storyTask"] as? [String: Any], task["done"] != nil {
      makingStory = false
    }
    if let task = object["lookTask"] as? [String: Any], let id = task["id"] as? String {
      if task["done"] != nil { fetchingLooks.remove(id) } else { fetchingLooks.insert(id) }
    }
    if let error = object["error"] as? String {
      // With a state (the change undone) that state already answered the change in flight.
      if object["state"] == nil { inFlight = max(0, inFlight - 1) }
      describing = false
      describingSound = false
      makingStory = false
      self.error = error
    }
  }

  private func receive(state object: Any) {
    inFlight = max(0, inFlight - 1)
    guard let data = try? JSONSerialization.data(withJSONObject: object),
          let state = try? JSONDecoder().decode(StudioState.self, from: data)
    else { return }
    error = nil
    plan = state.plan
    timeline = state.timeline
    canUndo = state.canUndo
    canRedo = state.canRedo
    readingLayout = state.readingLayout ?? false
    presets = state.presets ?? []
    preset = state.preset
    if state.sound?.mix != sound?.mix { soundError = nil }
    sound = state.sound
    soundPresets = state.soundPresets ?? []
    soundPreset = state.soundPreset
    reference = state.reference
    story = state.doc.story
    storyCut = state.plan.story
    if inFlight == 0 {
      // A slider still moving would jump back to an older value; only settle when caught up.
      quiet = true
      settings = state.doc.settings
      quiet = false
      trimStart = state.doc.trim?.first ?? 0
      trimEnd = state.doc.trim?.last ?? duration
      clips = state.doc.sounds ?? []
    }
    if let selected, selected >= timeline.count { self.selected = nil }
    if let selectedClip, selectedClip >= clips.count { self.selectedClip = nil }
    outputSize = CGSize(width: state.plan.width, height: state.plan.height)
    if asset == nil { prepare(video: state.plan.video) }
    updatePreview()
    // A new mix plays once it's made; until then the last one keeps playing, unless the story
    // changed under it (the old mix is on the old clock).
    if let sound, sound.ready {
      useMix(sound.mix)
    } else if sound == nil || state.plan.story?.cut != playingCut {
      useMix(nil)
    }
  }

  // MARK: Requests

  func request(_ op: String, _ fields: [String: Any] = [:]) {
    var message = fields
    message["op"] = op
    if op != "export" { inFlight += 1 }
    send(message)
  }

  /// Sends the settings at most every 50 ms while a slider moves, and always the last value.
  private func sendSettings() {
    let wait = 0.05 - Date().timeIntervalSince(lastSettingsSent)
    if wait <= 0 {
      flushSettings()
    } else if !settingsQueued {
      settingsQueued = true
      DispatchQueue.main.asyncAfter(deadline: .now() + wait) { [weak self] in
        self?.settingsQueued = false
        self?.flushSettings()
      }
    }
  }

  private func flushSettings() {
    lastSettingsSent = Date()
    guard let data = try? JSONEncoder().encode(settings),
          let object = try? JSONSerialization.jsonObject(with: data)
    else { return }
    request("settings", ["settings": object])
  }

  func moveZoom(_ index: Int, start: Double, end: Double, scale: Double? = nil) {
    guard timeline.indices.contains(index) else { return }
    let zoom = timeline[index]
    // Show it where it was dropped until Scrawl answers.
    timeline[index].start = start
    timeline[index].end = end
    if let scale { timeline[index].scale = scale }
    request("zoom", ["index": index, "start": Int(start.rounded()), "end": Int(end.rounded()), "scale": scale ?? zoom.scale])
  }

  func addZoom(at t: Double) {
    request("addZoom", ["t": Int(max(0, t).rounded())])
  }

  func removeSelected() {
    guard let selected, timeline.indices.contains(selected) else { return }
    request("removeZoom", ["index": selected])
    self.selected = nil
  }

  func resetSelected() {
    guard let selected, timeline.indices.contains(selected) else { return }
    request("resetZoom", ["index": selected])
  }

  /// A clip's latest change, sent at most every 80 ms while a slider moves.
  func queueClip(_ index: Int) {
    guard !clipQueued.contains(index) else { return }
    clipQueued.insert(index)
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.08) { [weak self] in
      guard let self else { return }
      self.clipQueued.remove(index)
      guard self.clips.indices.contains(index) else { return }
      self.request("editSound", ["index": index, "clip": self.clips[index].any])
    }
  }

  func setTrim(start: Double, end: Double) {
    trimStart = start
    trimEnd = end
    request("trim", ["start": Int(start.rounded()), "end": Int(end.rounded())])
  }

  func exportVideo() {
    guard case .running = exportState else {
      exportState = .running(0)
      request("export")
      return
    }
  }

  // MARK: Playback

  private func prepare(video: String) {
    let asset = AVURLAsset(url: URL(filePath: video))
    self.asset = asset
    playerAsset = asset
    let item = AVPlayerItem(asset: asset)
    player.replaceCurrentItem(with: item)
    player.actionAtItemEnd = .pause
    timeObserver = player.addPeriodicTimeObserver(forInterval: CMTime(value: 1, timescale: 30), queue: .main) { [weak self] time in
      MainActor.assumeIsolated {
        guard let self else { return }
        self.playhead = time.seconds * 1000
        if self.playing, self.playhead >= self.playEnd - 1 {
          self.player.pause()
          self.playing = false
        }
      }
    }
  }

  /// Plays the video with `path`'s audio instead of its own (none: its own again), cut as the
  /// story is when there is one.
  func useMix(_ path: String?) {
    let url = playsMix ? path.map { URL(filePath: $0) } : nil
    let story = plan?.story
    guard url != mixURL || story?.cut != playingCut, let asset else { return }
    mixURL = url
    playingCut = story?.cut
    let voice = plan.flatMap { plan in plan.audio.map { (URL(filePath: $0), plan.audioStartMs, plan.audioLengthMs) } }
    Task { @MainActor in
      var playable: AVAsset = asset
      if url != nil || story != nil {
        guard let made = await Self.compose(asset, story: story, mix: url, voice: voice) else {
          // Not playable: the next state tries again.
          if self.mixURL == url { self.mixURL = nil }
          if self.playingCut == story?.cut { self.playingCut = nil }
          return
        }
        playable = made
      }
      // A newer mix or story was asked for while this one was being put together.
      guard self.mixURL == url, self.playingCut == story?.cut else { return }
      let wasPlaying = self.playing
      self.player.pause()
      self.playerAsset = playable
      self.player.replaceCurrentItem(with: AVPlayerItem(asset: playable))
      self.composition = nil
      self.renderSize = .zero
      self.updatePreview()
      self.seek(self.playhead)
      if wasPlaying { self.player.play() }
    }
  }

  /// The recording's video, cut as `story` is (each piece at its speed, a held frame stretched),
  /// with `mix` under it, or with a story and no mix, the pieces of `voice` played in real time.
  static func compose(_ asset: AVAsset, story: ExportPlan.Story?, mix: URL?, voice: (URL, Int, Int)?) async -> AVAsset? {
    let made = AVMutableComposition()
    guard let duration = try? await asset.load(.duration),
          let video = try? await asset.loadTracks(withMediaType: .video).first,
          let track = made.addMutableTrack(withMediaType: .video, preferredTrackID: kCMPersistentTrackID_Invalid)
    else { return nil }
    track.preferredTransform = (try? await video.load(.preferredTransform)) ?? .identity
    func cm(_ ms: Double) -> CMTime { CMTime(value: CMTimeValue(ms.rounded()), timescale: 1000) }
    if let story {
      var at = CMTime.zero
      for row in story.cut where row.count == 3 {
        var from = cm(row[0]), span = cm(row[1] - row[0])
        if span <= .zero {
          // A held frame: the one just before, stretched.
          from = CMTimeMaximum(.zero, from - cm(34))
          span = cm(34)
        }
        if from + span > duration { span = duration - from }
        let length = cm(row[2])
        guard span > .zero, length > .zero,
              (try? track.insertTimeRange(CMTimeRange(start: from, duration: span), of: video, at: at)) != nil
        else { continue }
        track.scaleTimeRange(CMTimeRange(start: at, duration: span), toDuration: length)
        at = at + length
      }
    } else if (try? track.insertTimeRange(CMTimeRange(start: .zero, duration: duration), of: video, at: .zero)) == nil {
      return nil
    }
    let length = track.timeRange.duration
    guard let audioTrack = made.addMutableTrack(withMediaType: .audio, preferredTrackID: kCMPersistentTrackID_Invalid) else { return made }
    if let mix {
      let file = AVURLAsset(url: mix)
      if let audio = try? await file.loadTracks(withMediaType: .audio).first,
         let mixDuration = try? await file.load(.duration) {
        try? audioTrack.insertTimeRange(CMTimeRange(start: .zero, duration: CMTimeMinimum(length, mixDuration)), of: audio, at: .zero)
      }
    } else if let story, let voice,
              let audio = try? await AVURLAsset(url: voice.0).loadTracks(withMediaType: .audio).first {
      let (start, available) = (voice.1, voice.2)
      for (from, to, at) in story.voiced {
        let end = min(to, Double(available))
        guard end > from else { continue }
        if cm(at) > audioTrack.timeRange.end {
          audioTrack.insertEmptyTimeRange(CMTimeRange(start: audioTrack.timeRange.end, duration: cm(at) - audioTrack.timeRange.end))
        }
        try? audioTrack.insertTimeRange(CMTimeRange(start: cm(Double(start) + from), duration: cm(end - from)), of: audio, at: cm(at))
      }
    }
    return made
  }

  private func updatePreview() {
    guard let plan, let asset = playerAsset else { return }
    let scale = min(1, 1600 / Double(max(plan.width, plan.height)))
    let size = CGSize(width: (Double(plan.width) * scale).rounded(), height: (Double(plan.height) * scale).rounded())
    box.set(PlanRenderer(plan: plan, scale: scale, preview: true))
    if size == renderSize, composition != nil {
      refresh()
      return
    }
    renderSize = size
    let box = box
    Task {
      guard let made = try? await AVMutableVideoComposition.videoComposition(with: asset, applyingCIFiltersWithHandler: { request in
        // The player's time is the story's when there is one; the picture is the video's then.
        let scene = request.compositionTime.seconds * 1000
        guard let renderer = box.get() else {
          request.finish(with: request.sourceImage, context: box.context)
          return
        }
        request.finish(with: renderer.frame(source: request.sourceImage, ms: renderer.videoMs(scene), scene: scene), context: box.context)
      }) else { return }
      // The player moved on to another asset (a new mix) meanwhile: that one builds its own.
      guard self.playerAsset === asset else { return }
      made.renderSize = size
      made.frameDuration = CMTime(value: 1, timescale: 60)
      self.composition = made
      self.player.currentItem?.videoComposition = made
      self.refresh()
    }
  }

  /// Redraws the frame on screen after the plan changed, when nothing is playing.
  private func refresh() {
    if !playing, let composition, let item = player.currentItem {
      item.videoComposition = composition.mutableCopy() as? AVVideoComposition
      seek(playhead)
    }
    if still != nil { renderStill(at: playhead) }
  }

  func seek(_ ms: Double, exact: Bool = true) {
    playhead = max(0, min(span, ms))
    let time = CMTime(seconds: playhead / 1000, preferredTimescale: 600)
    let tolerance = exact ? CMTime.zero : CMTime(value: 1, timescale: 30)
    player.seek(to: time, toleranceBefore: tolerance, toleranceAfter: tolerance)
  }

  func togglePlay() {
    if playing {
      player.pause()
      playing = false
    } else {
      if playhead >= playEnd - 50 || playhead < playStart { seek(playStart) }
      player.play()
      playing = true
    }
  }

  func step(_ ms: Double) {
    if playing { togglePlay() }
    seek(playhead + ms)
  }

  /// For `--render`: the composited frame at `ms` as a still, instead of the live player.
  func renderStill(at ms: Double) {
    guard let asset = playerAsset, let composition else { return }
    let generator = AVAssetImageGenerator(asset: asset)
    generator.videoComposition = composition
    generator.requestedTimeToleranceBefore = .zero
    generator.requestedTimeToleranceAfter = .zero
    generator.appliesPreferredTrackTransform = true
    let time = CMTime(seconds: ms / 1000, preferredTimescale: 600)
    if let image = try? generator.copyCGImage(at: time, actualTime: nil) {
      still = NSImage(cgImage: image, size: NSSize(width: image.width, height: image.height))
    }
  }

  func waitForComposition() async {
    for _ in 0..<100 where composition == nil {
      try? await Task.sleep(for: .milliseconds(50))
    }
  }
}

// MARK: - Views

private let accent = Color(red: 0.36, green: 0.42, blue: 1.0)

struct StudioView: View {
  @ObservedObject var model: StudioModel

  var body: some View {
    HStack(spacing: 0) {
      VStack(spacing: 0) {
        header
        StudioPreview(model: model)
          .padding(.horizontal, 20)
          .padding(.top, 8)
        transport
        StudioTimeline(model: model)
          .frame(height: model.showsSoundLane ? 186 : 150)
          .padding(.horizontal, 16)
          .padding(.bottom, 14)
      }
      .frame(minWidth: 560)
      .background(Color(nsColor: .windowBackgroundColor))
      Divider()
      StudioInspector(model: model)
        .frame(width: 290)
    }
  }

  private var header: some View {
    HStack(spacing: 10) {
      VStack(alignment: .leading, spacing: 1) {
        Text("Studio").font(.headline)
        Text(model.title).font(.caption).foregroundStyle(.secondary).lineLimit(1)
      }
      Spacer()
      Button { model.request("undo") } label: { Image(systemName: "arrow.uturn.backward") }
        .disabled(!model.canUndo)
        .help("Undo (⌘Z)")
      Button { model.request("redo") } label: { Image(systemName: "arrow.uturn.forward") }
        .disabled(!model.canRedo)
        .help("Redo (⇧⌘Z)")
      StoryButton(model: model)
      Button("Reset") { model.request("resetAll") }
        .help("Every setting and zoom back to Studio's defaults")
      ExportButton(model: model)
    }
    .buttonStyle(.bordered)
    .controlSize(.regular)
    .padding(.leading, 78)
    .padding(.trailing, 16)
    .frame(height: 52)
  }

  private var transport: some View {
    HStack(spacing: 12) {
      Button(action: model.togglePlay) {
        Image(systemName: model.playing ? "pause.fill" : "play.fill")
          .frame(width: 18)
      }
      .buttonStyle(.borderless)
      .keyboardShortcut(.space, modifiers: [])
      .help("Play or pause (Space)")
      Text("\(clock(model.playhead)) / \(clock(model.storyCut == nil ? model.trimEnd - model.trimStart : model.span))")
        .font(.system(.callout, design: .monospaced))
        .foregroundStyle(.secondary)
      Spacer()
      if let error = model.error {
        Text(error).font(.caption).foregroundStyle(.red).lineLimit(1)
      }
      Text(sizeLabel).font(.caption).foregroundStyle(.secondary)
    }
    .padding(.horizontal, 22)
    .frame(height: 40)
  }

  private var sizeLabel: String {
    "\(Int(model.outputSize.width))×\(Int(model.outputSize.height)) · \(model.settings.output.fps) fps"
  }
}

func clock(_ ms: Double) -> String {
  let total = max(0, ms) / 1000
  let minutes = Int(total) / 60
  let seconds = total - Double(minutes * 60)
  return String(format: "%d:%04.1f", minutes, seconds)
}

/// Create story: cuts the recording into a story (the quiet left out, the busy sped through, one
/// break); then Remove story goes back to the whole recording.
struct StoryButton: View {
  @ObservedObject var model: StudioModel

  var body: some View {
    if model.story != nil, !model.makingStory {
      Button { model.request("clearStory") } label: {
        Label("Remove story", systemImage: "film.stack")
      }
      .help("Back to the whole recording, its zooms and its trim")
    } else {
      Button { model.makeStory() } label: {
        HStack(spacing: 6) {
          if model.makingStory {
            ProgressView().controlSize(.small)
          } else {
            Image(systemName: "wand.and.stars")
          }
          Text(model.makingStory ? "Creating…" : "Create story")
        }
      }
      .disabled(model.makingStory)
      .help("Cut a story from everything recorded: the words, ink and marks in real time, the quiet left out, busy stretches sped through, and one break that gets the camera's punch in, the zooms and the music's drop")
    }
  }
}

/// The story's beats on the timeline (opening, line, break, landing), with its sped pieces.
struct StudioStoryLane: View {
  let story: StudioStory
  let x: (Double) -> CGFloat
  let height: CGFloat

  var body: some View {
    Canvas { ctx, size in
      for beat in story.beats {
        let (x0, x1) = (x(beat.fromMs), x(beat.toMs))
        let rect = CGRect(x: x0, y: 0, width: max(2, x1 - x0 - 1), height: height)
        let color: Color = switch beat.kind {
        case "break": accent
        case "open": .teal.opacity(0.7)
        case "landing": .indigo.opacity(0.55)
        default: .secondary.opacity(0.3)
        }
        ctx.fill(Path(roundedRect: rect, cornerRadius: 5), with: .color(color))
        let name = switch beat.kind {
        case "open": "Opening"
        case "line": "Line"
        case "break": "Break"
        default: "Landing"
        }
        if rect.width > 44 {
          ctx.draw(Text(name).font(.system(size: 10, weight: .semibold)).foregroundColor(.white),
                   at: CGPoint(x: rect.minX + 7, y: rect.midY), anchor: .leading)
        }
      }
      // Sped pieces: a hatch and how much faster.
      var at = 0.0
      for s in story.segments {
        defer { at += s.lengthMs }
        let speed = (s.toMs - s.fromMs) / max(1, s.lengthMs)
        guard s.toMs > s.fromMs, speed > 1.05 else { continue }
        let (x0, x1) = (x(at), x(at + s.lengthMs))
        var hatch = Path()
        var hx = x0
        while hx < x1 {
          hatch.move(to: CGPoint(x: hx, y: height))
          hatch.addLine(to: CGPoint(x: min(x1, hx + 6), y: height - 6))
          hx += 4
        }
        ctx.stroke(hatch, with: .color(.white.opacity(0.7)), lineWidth: 1)
        if x1 - x0 > 22 {
          ctx.draw(Text(String(format: "%.0f×", speed)).font(.system(size: 8, weight: .bold)).foregroundColor(.white),
                   at: CGPoint(x: (x0 + x1) / 2, y: 6), anchor: .top)
        }
      }
      _ = size
    }
    .frame(height: height)
    .allowsHitTesting(false)
  }
}

struct ExportButton: View {
  @ObservedObject var model: StudioModel

  var body: some View {
    Button(action: model.exportVideo) {
      ZStack {
        // As wide as its widest label, so nothing in the header moves while it counts.
        HStack(spacing: 6) {
          ProgressView().controlSize(.small)
          Text("Exporting 100%").monospacedDigit()
        }
        .hidden()
        label
      }
    }
    .buttonStyle(.borderedProminent)
    .tint(accent)
    .keyboardShortcut("e", modifiers: .command)
    .disabled({ if case .running = model.exportState { return true } else { return false } }())
    .help(help)
  }

  private var label: some View {
    HStack(spacing: 6) {
      switch model.exportState {
      case .running(let progress):
        ProgressView(value: max(0.02, progress))
          .progressViewStyle(.circular)
          .controlSize(.small)
        Text("Exporting \(Int(progress * 100))%")
          .monospacedDigit()
      case .done:
        Image(systemName: "checkmark")
        Text("Exported")
      default:
        Image(systemName: "square.and.arrow.up")
        Text("Export")
      }
    }
  }

  private var help: String {
    switch model.exportState {
    case .done(let path): return "Saved to \(path)"
    case .failed(let error): return "Export failed: \(error)"
    default: return "Export the video to ~/Movies/Scrawl (⌘E)"
    }
  }
}

/// The live preview: AVPlayer through the plan, or a still for `--render`.
struct StudioPreview: View {
  @ObservedObject var model: StudioModel
  @State private var orbitStart: (orbit: Double, height: Double)?

  var body: some View {
    GeometryReader { geo in
      let fit = fitted(in: geo.size)
      ZStack {
        if let still = model.still {
          Image(nsImage: still).resizable().interpolation(.high)
        } else {
          PlayerLayerView(player: model.player)
        }
      }
      .frame(width: fit.width, height: fit.height)
      .clipShape(RoundedRectangle(cornerRadius: 6))
      .shadow(color: .black.opacity(0.18), radius: 10, y: 4)
      .position(x: geo.size.width / 2, y: geo.size.height / 2)
      .contentShape(Rectangle())
      .onTapGesture(perform: model.togglePlay)
      .gesture(DragGesture(minimumDistance: 4)
        .onChanged { drag in
          guard model.environmentOn else { return }
          let start = orbitStart ?? (model.env("camera.orbit")?.number ?? 0, model.env("camera.height")?.number ?? 8)
          orbitStart = start
          model.orbit(from: start, by: drag.translation)
        }
        .onEnded { _ in orbitStart = nil })
    }
  }

  private func fitted(in size: CGSize) -> CGSize {
    let aspect = model.previewAspect
    let (w, h) = (max(1, size.width), max(1, size.height))
    return w / h > aspect ? CGSize(width: h * aspect, height: h) : CGSize(width: w, height: w / aspect)
  }
}

struct PlayerLayerView: NSViewRepresentable {
  let player: AVPlayer

  func makeNSView(context _: Context) -> NSView {
    let view = NSView()
    view.wantsLayer = true
    let layer = AVPlayerLayer(player: player)
    layer.videoGravity = .resizeAspect
    layer.backgroundColor = NSColor.black.cgColor
    view.layer = layer
    return view
  }

  func updateNSView(_: NSView, context _: Context) {}
}

// MARK: Timeline

struct StudioTimeline: View {
  @ObservedObject var model: StudioModel
  @State private var drag: (index: Int, start: Double, end: Double)?
  @State private var trimDrag: (start: Double, end: Double)?
  @State private var dropping = false

  private let rulerHeight: CGFloat = 22
  private let laneHeight: CGFloat = 34
  private let edge: CGFloat = 7

  var body: some View {
    GeometryReader { geo in
      let width = geo.size.width
      let x = { (t: Double) -> CGFloat in CGFloat(t / model.span) * width }
      let t = { (x: CGFloat) -> Double in Double(max(0, min(width, x)) / max(1, width)) * model.span }
      let trim = trimDrag ?? (model.trimStart, model.trimEnd)
      let story = model.story != nil && model.storyCut != nil
      ZStack(alignment: .topLeading) {
        // Ruler: click or drag to move the playhead.
        ruler(width: width)
          .frame(height: rulerHeight)
          .contentShape(Rectangle())
          .gesture(DragGesture(minimumDistance: 0).onChanged { value in
            model.seek(t(value.location.x), exact: false)
          }.onEnded { value in model.seek(t(value.location.x)) })

        if story, let shape = model.story {
          // The story's shape in place of the zooms (they are the break's).
          StudioStoryLane(story: shape, x: x, height: laneHeight - 6)
            .offset(y: rulerHeight + 9)
        } else {
          // Zoom lane.
          lane(label: "Zoom")
            .offset(y: rulerHeight + 6)
            .frame(height: laneHeight)
            .contentShape(Rectangle())
            .onTapGesture(count: 2) { location in model.addZoom(at: t(location.x)) }
            .onTapGesture {
              model.selected = nil
              model.selectedClip = nil
            }
          ForEach(Array(model.timeline.enumerated()), id: \.offset) { index, zoom in
            zoomBlock(index: index, zoom: zoom, x: x, t: t)
          }
        }

        // What happened: clicks, scrolls, keys, ink, and what was said.
        activity(x: x)
          .offset(y: rulerHeight + laneHeight + 14)

        // The music's sections, bars and hits, and sounds laid on the timeline.
        if model.showsSoundLane {
          StudioSoundLane(model: model, width: width, height: soundHeight)
            .offset(y: soundTop)
        }
        if dropping {
          RoundedRectangle(cornerRadius: 6).strokeBorder(Color.accentColor, style: StrokeStyle(lineWidth: 2, dash: [5, 4]))
            .allowsHitTesting(false)
        }

        // Trimmed-off parts (a story is cut already).
        if !story {
          Rectangle().fill(Color.black.opacity(0.35))
            .frame(width: max(0, x(trim.0)))
            .allowsHitTesting(false)
          Rectangle().fill(Color.black.opacity(0.35))
            .frame(width: max(0, width - x(trim.1)))
            .offset(x: x(trim.1))
            .allowsHitTesting(false)
          trimHandle(at: x(trim.0), leading: true, t: t)
          trimHandle(at: x(trim.1), leading: false, t: t)
        }

        // Playhead.
        Rectangle().fill(Color.accentColor)
          .frame(width: 2)
          .offset(x: x(model.playhead) - 1)
          .allowsHitTesting(false)
      }
      // Audio files dropped on the timeline go where they're dropped.
      .onDrop(of: [.fileURL], isTargeted: $dropping) { providers, location in
        let at = t(location.x)
        for provider in providers {
          _ = provider.loadObject(ofClass: URL.self) { url, _ in
            guard let url else { return }
            DispatchQueue.main.async { model.addSound(url, at: at) }
          }
        }
        return !providers.isEmpty
      }
    }
  }

  private var soundTop: CGFloat { rulerHeight + laneHeight + 54 }
  private let soundHeight: CGFloat = 30

  private func ruler(width: CGFloat) -> some View {
    Canvas { ctx, size in
      let seconds = model.span / 1000
      let step: Double = seconds > 120 ? 15 : seconds > 50 ? 5 : seconds > 12 ? 2 : 1
      var s = 0.0
      while s <= seconds {
        let x = CGFloat(s / seconds) * size.width
        ctx.fill(Path(CGRect(x: x, y: size.height - 6, width: 1, height: 6)), with: .color(.secondary.opacity(0.5)))
        if x + 34 < size.width {
          ctx.draw(Text(clock(s * 1000).replacingOccurrences(of: ".0", with: "")).font(.system(size: 9)).foregroundColor(.secondary),
                   at: CGPoint(x: x + 8, y: 6), anchor: .topLeading)
        }
        s += step
      }
    }
  }

  private func lane(label: String) -> some View {
    RoundedRectangle(cornerRadius: 6)
      .fill(Color.secondary.opacity(0.08))
      .overlay(alignment: .leading) {
        Text(label).font(.system(size: 9, weight: .medium)).foregroundStyle(.tertiary).padding(.leading, 6)
      }
  }

  private func zoomBlock(index: Int, zoom: StudioZoom, x: @escaping (Double) -> CGFloat, t: @escaping (CGFloat) -> Double) -> some View {
    let span = drag.flatMap { $0.index == index ? ($0.start, $0.end) : nil } ?? (zoom.start, zoom.end)
    let left = x(span.0), right = x(min(model.duration, span.1))
    let selected = model.selected == index
    let wide = zoom.scale <= 1.001
    let fill = wide ? Color.secondary.opacity(0.25) : (zoom.manual ? accent : accent.opacity(0.55))
    return RoundedRectangle(cornerRadius: 5)
      .fill(fill)
      .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(Color.white.opacity(selected ? 0.95 : 0), lineWidth: 2))
      .overlay(alignment: .leading) {
        Text(wide ? "Wide" : String(format: "%.1f×", zoom.scale))
          .font(.system(size: 10, weight: .semibold))
          .foregroundStyle(.white)
          .padding(.leading, 7)
          .lineLimit(1)
      }
      .frame(width: max(8, right - left), height: laneHeight - 6)
      .offset(x: left, y: rulerHeight + 9)
      .help(zoom.manual ? "Changed by hand · drag to move, drag an edge to resize" : "Automatic · drag to move, drag an edge to resize")
      .gesture(
        DragGesture(minimumDistance: 2)
          .onChanged { value in
            let startX = value.startLocation.x
            let width = right - left
            let dt = Double(value.translation.width / max(1, x(model.duration))) * model.duration
            var start = zoom.start, end = zoom.end
            if startX < edge {
              start = min(zoom.end - 200, max(0, zoom.start + dt))
            } else if startX > width - edge {
              end = max(zoom.start + 200, min(model.duration, zoom.end + dt))
            } else {
              let length = zoom.end - zoom.start
              start = min(model.duration - length, max(0, zoom.start + dt))
              end = start + length
            }
            drag = (index, start, end)
            model.selected = index
          }
          .onEnded { _ in
            if let drag { model.moveZoom(drag.index, start: drag.start, end: drag.end) }
            drag = nil
          }
      )
      .onTapGesture {
        model.selected = index
        model.selectedClip = nil
        model.seek(zoom.start)
      }
  }

  private func activity(x: @escaping (Double) -> CGFloat) -> some View {
    Canvas { ctx, size in
      for words in model.words {
        guard let t0 = model.onTimeline(words.t0), let t1 = model.onTimeline(words.t1) else { continue }
        let rect = CGRect(x: x(t0), y: 18, width: max(2, x(t1) - x(t0)), height: 14)
        ctx.fill(Path(roundedRect: rect, cornerRadius: 3), with: .color(.secondary.opacity(0.16)))
        if rect.width > 40 {
          ctx.draw(Text(words.text).font(.system(size: 9)).foregroundColor(.secondary),
                   in: rect.insetBy(dx: 4, dy: 1))
        }
      }
      for event in model.events {
        let color: Color = switch event.kind {
        case "click", "drag": .blue
        case "scroll": .gray
        case "key": .purple
        case "ink": .red
        default: .secondary
        }
        guard let at = model.onTimeline(event.t) else { continue }
        let px = x(at)
        ctx.fill(Path(roundedRect: CGRect(x: px - 1, y: 2, width: 2, height: 12), cornerRadius: 1), with: .color(color.opacity(0.85)))
      }
      _ = size
    }
    .frame(height: 36)
    .allowsHitTesting(false)
  }

  private func trimHandle(at px: CGFloat, leading: Bool, t: @escaping (CGFloat) -> Double) -> some View {
    RoundedRectangle(cornerRadius: 2)
      .fill(Color.yellow)
      .frame(width: 5, height: rulerHeight + laneHeight + 54 + (model.showsSoundLane ? soundHeight + 4 : 0))
      .offset(x: leading ? px : px - 5)
      .help(leading ? "Drag to trim the start" : "Drag to trim the end")
      .gesture(
        DragGesture(minimumDistance: 1, coordinateSpace: .named("timeline"))
          .onChanged { value in
            let now = trimDrag ?? (model.trimStart, model.trimEnd)
            let at = t(px + value.translation.width)
            trimDrag = leading ? (min(at, now.1 - 500), now.1) : (now.0, max(at, now.0 + 500))
            model.seek(leading ? trimDrag!.0 : trimDrag!.1, exact: false)
          }
          .onEnded { _ in
            if let trimDrag { model.setTrim(start: trimDrag.0, end: trimDrag.1) }
            trimDrag = nil
          }
      )
  }
}

// MARK: Inspector

struct StudioInspector: View {
  @ObservedObject var model: StudioModel

  var body: some View {
    SteadyScrollView {
      VStack(alignment: .leading, spacing: 18) {
        if let index = model.selected, model.timeline.indices.contains(index) {
          selectedZoom(index)
        }
        if let index = model.selectedClip, model.clips.indices.contains(index) {
          StudioClipInspector(model: model, index: index)
        }
        camera
        pointer
        StudioEnvironmentSection(model: model)
        if !model.environmentOn { frame }
        StudioSoundSection(model: model)
        video
      }
      .padding(16)
    }
    .background(Color(nsColor: .controlBackgroundColor))
  }

  private func section<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
    VStack(alignment: .leading, spacing: 10) {
      Text(title).font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary).textCase(.uppercase)
      content()
    }
  }

  private func slider(_ label: String, value: Binding<Double>, in range: ClosedRange<Double>, shown: String) -> some View {
    VStack(alignment: .leading, spacing: 2) {
      HStack {
        Text(label)
        Spacer()
        Text(shown).foregroundStyle(.secondary).monospacedDigit()
      }
      .font(.callout)
      Slider(value: value, in: range)
        .controlSize(.small)
    }
  }

  private func selectedZoom(_ index: Int) -> some View {
    let zoom = model.timeline[index]
    return section("Selected zoom") {
      Text("\(clock(zoom.start)) – \(clock(zoom.end))\(zoom.manual ? " · changed by hand" : " · automatic")")
        .font(.caption).foregroundStyle(.secondary)
      slider("Zoom", value: Binding(
        get: { zoom.scale },
        set: { model.moveZoom(index, start: zoom.start, end: zoom.end, scale: ($0 * 10).rounded() / 10) }
      ), in: 1...4, shown: String(format: "%.1f×", zoom.scale))
      HStack {
        if zoom.manual, zoom.anchor != nil {
          Button("Back to automatic") { model.resetSelected() }
        }
        Spacer()
        Button("Delete", role: .destructive) { model.removeSelected() }
          .keyboardShortcut(.delete, modifiers: [])
      }
      .controlSize(.small)
    }
  }

  private var camera: some View {
    section("Camera") {
      Toggle("Zoom toward clicks", isOn: $model.settings.autoZoom)
      slider("Zoom", value: $model.settings.zoom, in: 1...3, shown: String(format: "%.1f×", model.settings.zoom))
        .disabled(!model.settings.autoZoom)
      slider("Movement", value: $model.settings.smoothness, in: 0.3...2.0,
             shown: model.settings.smoothness < 0.6 ? "Snappy" : model.settings.smoothness > 1.3 ? "Slow" : "Smooth")
      VStack(alignment: .leading, spacing: 4) {
        Text("Follow the pointer").font(.callout)
        Picker("", selection: $model.settings.follow) {
          Text("Ahead").tag("ahead")
          Text("Loose").tag("deadZone")
          Text("Center").tag("center")
          Text("Still").tag("still")
        }
        .pickerStyle(.segmented)
        .labelsHidden()
      }
      if model.settings.follow == "deadZone" {
        slider("Free area", value: $model.settings.deadZone, in: 0.05...0.4, shown: "\(Int(model.settings.deadZone * 100))%")
      }
      if model.readingLayout && model.settings.follow == "ahead" {
        HStack(spacing: 6) {
          ProgressView().controlSize(.small)
          Text("Reading the screen's layout…").font(.caption).foregroundStyle(.secondary)
        }
      }
      slider("Anticipation", value: $model.settings.anticipation, in: 0...1, shown: String(format: "%.2f s", model.settings.anticipation))
      slider("Hold after activity", value: $model.settings.hold, in: 0.5...6, shown: String(format: "%.1f s", model.settings.hold))
      Toggle("Zoom out to scroll", isOn: $model.settings.zoomOutOnScroll)
      Text("Double-click the zoom lane to add a zoom; drag one to move it, its edges to resize.")
        .font(.caption).foregroundStyle(.tertiary)
    }
  }

  private var pointer: some View {
    section("Pointer") {
      if model.hasPointer {
        Toggle("Show the pointer", isOn: $model.settings.cursor.show)
        Group {
          slider("Size", value: $model.settings.cursor.size, in: 0.5...3, shown: String(format: "%.1f×", model.settings.cursor.size))
          slider("Smoothing", value: $model.settings.cursor.smoothing, in: 0...1, shown: "\(Int(model.settings.cursor.smoothing * 100))%")
          Toggle("Hide while resting", isOn: $model.settings.cursor.hideWhenIdle)
          Toggle("Press in on clicks", isOn: $model.settings.cursor.clickEffect)
        }
        .disabled(!model.settings.cursor.show)
      } else {
        Text("This capture has the pointer in the picture. Turn on the studio experiment and record again to restyle it.")
          .font(.caption).foregroundStyle(.secondary)
          .fixedSize(horizontal: false, vertical: true)
      }
    }
  }

  private var frame: some View {
    section("Frame") {
      slider("Padding", value: $model.settings.background.padding, in: 0...0.15,
             shown: model.settings.background.padding < 0.002 ? "None" : "\(Int((model.settings.background.padding * 100).rounded()))%")
      Group {
        slider("Corners", value: $model.settings.background.radius, in: 0...0.05, shown: "\(Int((model.settings.background.radius * 1000).rounded()))")
        Toggle("Shadow", isOn: $model.settings.background.shadow)
        HStack(spacing: 8) {
          ForEach(model.wallpapers, id: \.self) { wallpaper in
            Button { model.settings.background.wallpaper = wallpaper.name } label: {
              Circle().fill(wallpaper.gradient)
                .frame(width: 26, height: 26)
                .overlay(Circle().strokeBorder(Color.primary.opacity(model.settings.background.wallpaper == wallpaper.name ? 0.9 : 0.12),
                                               lineWidth: model.settings.background.wallpaper == wallpaper.name ? 2 : 1))
            }
            .buttonStyle(.plain)
            .help(wallpaper.name.capitalized)
          }
        }
      }
      .disabled(model.settings.background.padding < 0.002)
    }
  }

  private var video: some View {
    section("Video") {
      Picker("Shape", selection: $model.settings.output.aspect) {
        Text(model.environmentOn ? "Scene" : "Original").tag("source")
        Text("16:9").tag("wide")
        Text("9:16").tag("vertical")
        Text("1:1").tag("square")
      }
      .pickerStyle(.segmented)
      .labelsHidden()
      HStack {
        Picker("Size", selection: $model.settings.output.shortEdge) {
          Text("1080p").tag(1080)
          Text("4K").tag(2160)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        Picker("Frames", selection: $model.settings.output.fps) {
          Text("30 fps").tag(30)
          Text("60 fps").tag(60)
        }
        .pickerStyle(.segmented)
        .labelsHidden()
      }
    }
  }
}

// MARK: - Window

enum Studio {
  static func run(arguments: [String]) -> Never {
    let first = readLine() ?? "{}"
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    let rendering = option("--render", in: arguments) != nil
    let window = MainActor.assumeIsolated { StudioWindow(first: first, playsMix: !rendering) }
    if let path = option("--render", in: arguments) {
      let at = option("--at", in: arguments).flatMap(Double.init)
      MainActor.assumeIsolated {
        Task { @MainActor in
          await window.render(to: URL(filePath: path), at: at)
          exit(0)
        }
      }
      app.run()
      exit(0)
    }
    app.delegate = window
    withExtendedLifetime(window) { app.run() }
    exit(0)
  }
}

@MainActor
final class StudioWindow: NSObject, NSApplicationDelegate, NSWindowDelegate {
  let model = StudioModel()
  private var window: NSWindow?
  private var monitor: Any?
  private lazy var keys = HelperWindowKeys(window: { [weak self] in self?.window })

  init(first: String, playsMix: Bool = true) {
    super.init()
    model.playsMix = playsMix
    model.load(first)
  }

  /// Scrawl Studio's editor process for this window, when Scrawl Studio shows it (one app, many
  /// windows); nil when the window is this process's own (`scrawl-helper studio`).
  private var host: StudioHost?
  /// Scrawl Studio forgets the window when it closes.
  var onClose: (() -> Void)?

  /// A window Scrawl Studio shows for `host` (`scrawl studio BUNDLE --serve`), whose first line
  /// was `first`.
  init(host: StudioHost, first: String) {
    super.init()
    self.host = host
    model.send = { [weak host] message in host?.send(message) }
    model.load(first)
  }

  /// Shows a hosted window in front and starts reading its editor's lines.
  func showHosted() {
    guard let host else { return }
    let window = makeWindow()
    window.delegate = self
    window.center()
    window.title = model.title.isEmpty ? "Studio" : model.title
    self.window = window
    window.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
    monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
      guard let self, event.window === self.window else { return event }
      return self.key(event) ? nil : event
    }
    let model = model
    host.readLines { line in model.receive(line: line) }
  }

  private func makeWindow() -> NSWindow {
    let window = NSWindow(
      contentRect: NSRect(x: 0, y: 0, width: 1240, height: 800),
      styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
      backing: .buffered,
      defer: false
    )
    window.titlebarAppearsTransparent = true
    window.titleVisibility = .hidden
    window.title = "Studio"
    window.minSize = NSSize(width: 900, height: 620)
    window.isReleasedWhenClosed = false
    let host = FirstClickHostingView(rootView: StudioView(model: model))
    host.safeAreaRegions = []
    window.contentView = host
    return window
  }

  func applicationDidFinishLaunching(_: Notification) {
    let window = makeWindow()
    window.delegate = self
    window.center()
    self.window = window
    _ = keys
    keys.show(window)
    monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
      guard let self else { return event }
      return self.key(event) ? nil : event
    }
    readCommands()
  }

  /// ⌘Z, ⇧⌘Z, ⌫ (the selected zoom), ←/→ a frame (⇧ a second).
  private func key(_ event: NSEvent) -> Bool {
    // Typing in a field (a description, a preset's name) keeps its keys.
    if let editor = window?.firstResponder as? NSTextView, editor.isEditable { return false }
    let flags = event.modifierFlags.intersection([.command, .shift, .option, .control])
    let key = event.charactersIgnoringModifiers?.lowercased()
    switch (flags, key, event.keyCode) {
    case (.command, "z", _): model.request("undo"); return true
    case ([.command, .shift], "z", _): model.request("redo"); return true
    case ([], _, 51), ([], _, 117):
      if model.selectedClip != nil { model.removeSelectedClip() } else { model.removeSelected() }
      return true
    case (_, _, 123): model.step(flags.contains(.shift) ? -1000 : -1000 / 30); return true
    case (_, _, 124): model.step(flags.contains(.shift) ? 1000 : 1000 / 30); return true
    default: return false
    }
  }

  func windowWillClose(_: Notification) {
    if let host {
      // The editor finishes an export in flight, then ends when its input closes.
      host.close()
      if let monitor { NSEvent.removeMonitor(monitor) }
      monitor = nil
      onClose?()
      return
    }
    keys.handBack()
    exit(0)
  }

  private func readCommands() {
    let model = model
    Thread.detachNewThread {
      while let line = readLine() {
        DispatchQueue.main.async { model.receive(line: line) }
      }
      DispatchQueue.main.async { exit(0) }
    }
  }

  func render(to url: URL, at ms: Double?) async {
    await model.waitForComposition()
    let at = ms ?? model.duration / 2
    model.seek(at)
    model.renderStill(at: at)
    let window = makeWindow()
    // A taller window shows more of the inspector, for checking its lower sections.
    let height = ProcessInfo.processInfo.environment["SCRAWL_STUDIO_RENDER_HEIGHT"].flatMap(Double.init) ?? 800
    window.setFrame(NSRect(x: 0, y: 0, width: 1240, height: height), display: false)
    window.layoutIfNeeded()
    try? await Task.sleep(for: .milliseconds(150))
    guard let view = window.contentView, let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
    view.cacheDisplay(in: view.bounds, to: rep)
    try? rep.representation(using: .png, properties: [:])?.write(to: url)
  }
}
