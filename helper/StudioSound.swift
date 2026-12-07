import AVFoundation
import AppKit
import SwiftUI
import UniformTypeIdentifiers

// Studio's Sound section and the timeline's sound lane (src/studio/sound.rs, music.rs).
// Scrawl sends the sound's properties in `init.sound` and, with each state, the plan's lane
// (sections, bars, chords, hits), the mix it renders to and whether that's ready, the presets, and
// the reference song. A finished render comes as `soundReady`; the preview then plays the video
// with that mix. A description answers with `described` (`what: "sound"`); reading a song and
// finding the closest take report through `soundTask`.

struct StudioSection: Decodable, Hashable {
  var startMs: Double
  var endMs: Double
  var kind: String
  var level: Int
}

struct StudioLane: Decodable {
  var tempo: Double
  var key: String
  var style: String
  var bars: [Double]
  var chords: [String]
  var sections: [StudioSection]
  var hits: [[JSONValue]]
}

struct StudioMatch: Decodable, Equatable {
  var score: Double
  var tempo: Double
  var key: Double
  var harmony: Double
  var groove: Double
  var tone: Double

  init?(_ o: [String: Any]?) {
    guard let o, let score = o["score"] as? Double else { return nil }
    self.score = score
    tempo = o["tempo"] as? Double ?? 0
    key = o["key"] as? Double ?? 0
    harmony = o["harmony"] as? Double ?? 0
    groove = o["groove"] as? Double ?? 0
    tone = o["tone"] as? Double ?? 0
  }
}

struct StudioSoundState: Decodable {
  var lane: StudioLane
  var mix: String
  var ready: Bool
  var music: Bool
  var match: StudioMatch?
}

struct StudioSoundPreset: Decodable, Hashable {
  var name: String
  var builtIn: Bool
  var style: String
}

struct StudioReference: Decodable, Equatable {
  var name: String
  var summary: String
  var path: String
}

enum StudioSoundTask: Equatable {
  case reading
  case matching(Double)
}

enum StudioSoundText {
  static let labels: [String: String] = [
    "music.style": "Style", "music.tempo": "Tempo", "music.key": "Key", "music.mode": "Mode",
    "music.energy": "Energy", "music.complexity": "Complexity", "music.swing": "Swing", "music.seed": "Take",
    "music.follow": "Follow the video", "music.ending": "Ending",
    "parts.drums": "Drums", "parts.kit": "Kit", "parts.bass": "Bass", "parts.bassPatch": "Bass sound",
    "parts.chords": "Chords", "parts.chordsPatch": "Chords sound", "parts.pad": "Pad", "parts.padPatch": "Pad sound",
    "parts.arp": "Arpeggio", "parts.arpPatch": "Arpeggio sound", "parts.lead": "Melody", "parts.leadPatch": "Melody sound",
    "hits.clicks": "Clicks", "hits.keys": "Typing", "hits.zooms": "Zooms", "hits.transitions": "Builds and drops",
    "hits.ink": "Drawing",
    "mix.music": "Music", "mix.voice": "Voice", "mix.ducking": "Ducking under speech", "mix.reverb": "Reverb",
    "mix.delay": "Echo", "mix.width": "Width", "mix.brightness": "Tone", "mix.warmth": "Warmth", "mix.punch": "Punch",
    "mix.loudness": "Loudness",
    "voice.chain": "Voice", "voice.denoise": "Denoise", "voice.tune": "Auto-tune", "voice.tuneSpeed": "Tune speed",
    "voice.pitch": "Pitch",
  ]

  static let sections: [(key: String, title: String)] = [
    ("music", "Music"), ("parts", "Instruments"), ("hits", "Effects on moments"), ("mix", "Mix"), ("voice", "Voice"),
  ]

  static func label(_ prop: StudioEnvProp) -> String { labels[prop.path] ?? prop.label }

  static func choice(_ s: String) -> String {
    switch s {
    case "lofi": "Lo-fi"
    case "dnb": "Drum & bass"
    case "fm": "FM"
    case "epiano": "Electric piano"
    default: s.count <= 2 ? s : s.prefix(1).uppercased() + s.dropFirst()
    }
  }

  static func shown(_ prop: StudioEnvProp, _ v: Double) -> String {
    switch prop.path {
    case "music.tempo": v < 1 ? "Auto" : "\(Int(v.rounded())) BPM"
    case "music.seed": "#\(Int(v.rounded()))"
    case "mix.loudness": String(format: "%.0f LUFS", v)
    case "voice.pitch": String(format: "%+.0f st", v)
    case "mix.brightness": v.magnitude < 0.02 ? "Neutral" : String(format: "%@ %d%%", v < 0 ? "Darker" : "Brighter", Int((v.magnitude * 100).rounded()))
    default: v < 0.005 && prop.path.hasPrefix("parts.") ? "Off" : "\(Int((v * 100).rounded()))%"
    }
  }

  static func symbol(_ style: String) -> String {
    switch style {
    case "ambient": "cloud"
    case "lofi": "cup.and.saucer"
    case "upbeat": "sun.max"
    case "house": "hifispeaker"
    case "synthwave": "sparkles"
    case "cinematic": "film"
    case "trap": "waveform.path"
    case "dnb": "bolt"
    case "piano": "pianokeys"
    case "chiptune": "gamecontroller"
    default: "music.note"
    }
  }

  static func colors(_ style: String) -> [Color] {
    let hex: [String] = switch style {
    case "ambient": ["#4fb3bf", "#2d4e8a"]
    case "lofi": ["#c98d5a", "#5b3a29"]
    case "upbeat": ["#ffd34e", "#ff7a3d"]
    case "house": ["#9b5cff", "#ff4f9a"]
    case "synthwave": ["#ff3fb4", "#3a1c8c"]
    case "cinematic": ["#2b3140", "#b8913a"]
    case "trap": ["#8c1d2b", "#14141a"]
    case "dnb": ["#2fd17c", "#0f5c5a"]
    case "piano": ["#e9e6df", "#8d8a85"]
    case "chiptune": ["#b6f23d", "#2bc5d9"]
    default: ["#888888", "#444444"]
    }
    return hex.map(Color.init(hex:))
  }

  static func sectionColor(_ kind: String) -> Color {
    switch kind {
    case "intro", "outro": Color(hex: "#6b7a99")
    case "verse": Color(hex: "#3aa89b")
    case "chorus": Color(hex: "#5c6bff")
    case "drop": Color(hex: "#e0479e")
    case "build": Color(hex: "#f08a24")
    case "break": Color(hex: "#8a8f98")
    default: Color.secondary
    }
  }
}

extension StudioModel {
  var soundOn: Bool { settings.sound["on"]?.bool ?? false }

  /// The lane shows when there's anything to hear on it.
  var showsSoundLane: Bool { sound != nil || !clips.isEmpty }

  var soundRendering: Bool {
    guard let sound else { return false }
    return !sound.ready && soundError == nil
  }

  func soundValue(_ path: String) -> JSONValue? { settings.sound[path] }

  func setSound(_ path: String, _ value: JSONValue) { settings.sound[path] = value }

  func soundNumber(_ prop: StudioEnvProp) -> Binding<Double> {
    Binding(get: { self.soundValue(prop.path)?.number ?? prop.min },
            set: { self.setSound(prop.path, .number(Swift.min(prop.max, Swift.max(prop.min, $0)))) })
  }

  func soundChoice(_ prop: StudioEnvProp) -> Binding<String> {
    Binding(get: { self.soundValue(prop.path)?.string ?? prop.choices.first ?? "" },
            set: { self.setSound(prop.path, .string($0)) })
  }

  func soundToggle(_ path: String) -> Binding<Bool> {
    Binding(get: { self.soundValue(path)?.bool ?? false }, set: { self.setSound(path, .bool($0)) })
  }

  func applySoundPreset(_ name: String) { request("soundPreset", ["name": name]) }
  func saveSoundPreset(_ name: String) { request("saveSoundPreset", ["name": name]) }
  func deleteSoundPreset(_ name: String) { request("deleteSoundPreset", ["name": name]) }

  /// Another take of the same settings: new melody and patterns.
  func reroll() {
    let seed = Int(soundValue("music.seed")?.number ?? 1)
    setSound("music.seed", .number(Double(seed % 999 + 1)))
  }

  func describeSound(_ text: String) {
    let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty else { return }
    describingSound = true
    describedSound = nil
    request("describeSound", ["text": text])
  }

  func chooseReference() {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.audio, .movie]
    panel.allowsMultipleSelection = false
    panel.message = "Choose a song: the music is made like it (its tempo, key, chords and groove), never copied."
    panel.prompt = "Make It Like This"
    guard panel.runModal() == .OK, let url = panel.url else { return }
    soundTask = .reading
    request("reference", ["path": url.path])
  }

  func forgetReference() { request("reference", [:]) }

  func matchReference() {
    soundTask = .matching(0)
    request("matchReference")
  }

  /// An audio file laid on the timeline at `t` (its length read first). A video's sound is
  /// taken; a file with no sound, a folder or a picture is turned away with why.
  func addSound(_ url: URL, at t: Double) {
    Task { @MainActor in
      var isDir: ObjCBool = false
      guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDir), !isDir.boolValue else {
        self.error = "\(url.lastPathComponent) is a folder: drop the audio files in it instead"
        return
      }
      let asset = AVURLAsset(url: url)
      let tracks = (try? await asset.loadTracks(withMediaType: .audio)) ?? []
      let seconds = (try? await asset.load(.duration).seconds) ?? 0
      guard !tracks.isEmpty, seconds.isFinite, seconds > 0.05 else {
        self.error = "\(url.lastPathComponent) has no sound Studio can read: use an audio file (or a video with sound)"
        return
      }
      let at = max(0, min(t, self.span - 100))
      self.request("addSound", ["path": url.path, "t": Int(at.rounded()), "fileMs": Int((seconds * 1000).rounded())])
    }
  }

  func chooseSound() {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.audio, .movie]
    panel.allowsMultipleSelection = true
    panel.prompt = "Add"
    panel.message = "Sounds to lay on the timeline at the playhead (\(clock(playhead)))"
    guard panel.runModal() == .OK else { return }
    for url in panel.urls { addSound(url, at: playhead) }
  }

  func clipNumber(_ index: Int, _ key: String) -> Double { clips.indices.contains(index) ? clips[index][key]?.number ?? 0 : 0 }
  func clipBool(_ index: Int, _ key: String) -> Bool { clips.indices.contains(index) ? clips[index][key]?.bool ?? false : false }

  /// Changes one field of a clip: shown at once, sent at most every 80 ms.
  func editClip(_ index: Int, _ key: String, _ value: JSONValue) {
    guard clips.indices.contains(index) else { return }
    clips[index][key] = value
    queueClip(index)
  }

  func moveClip(_ index: Int, to at: Double, length: Double) {
    guard clips.indices.contains(index) else { return }
    clips[index]["atMs"] = .number(max(0, at).rounded())
    clips[index]["lengthMs"] = .number(max(10, length).rounded())
    request("editSound", ["index": index, "clip": clips[index].any])
  }

  func removeSelectedClip() {
    guard let selectedClip, clips.indices.contains(selectedClip) else { return }
    // A slider change still waiting goes first, so it can't land on the clip after this one.
    flushClips()
    request("removeSound", ["index": selectedClip])
    self.selectedClip = nil
  }

  /// Whether a clip's file is still where it was laid from.
  func clipMissing(_ index: Int) -> Bool {
    guard clips.indices.contains(index), let path = clips[index]["path"]?.string else { return false }
    return !FileManager.default.fileExists(atPath: path)
  }

  /// The `soundReady`, `soundError`, `soundTask` and sound `described` messages.
  func receiveSound(_ object: [String: Any]) {
    if let ready = object["soundReady"] as? [String: Any], let mix = ready["mix"] as? String {
      if sound?.mix == mix {
        sound?.ready = true
        sound?.match = StudioMatch(ready["match"] as? [String: Any]) ?? sound?.match
        soundError = nil
        useMix(mix)
      }
    }
    if let failed = object["soundError"] as? [String: Any], let mix = failed["mix"] as? String, sound?.mix == mix {
      soundError = failed["error"] as? String ?? "The sound couldn't be made"
    }
    if let task = object["soundTask"] as? [String: Any] {
      if let progress = task["progress"] as? Double {
        soundTask = .matching(progress)
      } else if task["done"] != nil {
        soundTask = nil
      }
    }
  }

  func receiveDescribedSound(_ object: [String: Any]) {
    describingSound = false
    let understood = object["understood"] as? [String] ?? []
    let unknown = object["unknown"] as? [String] ?? []
    let byModel = (object["by"] as? String) == "model"
    let labels = understood.map { item in
      soundProps.first { $0.path == item }.map { StudioSoundText.label($0).lowercased() } ?? item
    }
    describedSound = StudioDescribed(understood: labels, unknown: unknown, byModel: byModel)
  }
}

extension JSONValue {
  /// As JSONSerialization takes it.
  var any: Any {
    switch self {
    case .null: NSNull()
    case let .bool(b): b
    case let .number(n): n
    case let .string(s): s
    case let .array(a): a.map(\.any)
    case let .object(o): o.mapValues(\.any)
    }
  }
}

// MARK: - Inspector

struct StudioSoundSection: View {
  @ObservedObject var model: StudioModel
  @State private var text = ""
  @State private var saving = false
  @State private var name = ""
  @FocusState private var nameFocused: Bool
  @State private var open: Set<String> = []

  var body: some View {
    InspectorSection(title: "Sound", id: "sound", summary: summary) {
      Toggle("Studio sound", isOn: model.soundToggle("on")).toggleStyle(.switch).controlSize(.mini).labelsHidden()
        .help("Music, sound effects and the voice mixed for the video (off: the recording's own audio)")
        .accessibilityLabel("Studio sound")
    } content: {
      presets
      describeField
      if model.soundOn {
        status
        reference
        saveRow
        ForEach(StudioSoundText.sections, id: \.key) { section in
          let props = model.soundProps.filter { $0.section == section.key && $0.path != "music.style" }
          if !props.isEmpty {
            DisclosureGroup(isExpanded: Binding(get: { open.contains(section.key) },
                                                set: { if $0 { open.insert(section.key) } else { open.remove(section.key) } })) {
              VStack(alignment: .leading, spacing: 8) {
                ForEach(props, id: \.self) { control($0) }
              }
              .padding(.top, 6)
            } label: {
              Text(section.title).font(.callout.weight(.medium))
            }
          }
        }
      }
      HStack {
        Button { model.chooseSound() } label: { Label("Add Sound…", systemImage: "plus") }
          .help("Lay an audio file on the timeline at the playhead (or drop files on the timeline)")
        Spacer()
      }
      .controlSize(.small)
      if !model.soundOn {
        Text("Off: the video keeps the recording's own sound. Pick a style to score it.")
          .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
      }
    }
  }

  private var summary: String {
    guard model.soundOn else { return model.clips.isEmpty ? "Off" : "Off · \(model.clips.count) laid" }
    if model.soundRendering { return "Mixing…" }
    if let lane = model.sound?.lane, model.sound?.music == true { return "\(StudioSoundText.choice(lane.style)) · \(Int(lane.tempo.rounded())) BPM" }
    return model.soundPreset ?? "On"
  }

  private var presets: some View {
    LazyVGrid(columns: [GridItem(.adaptive(minimum: 62, maximum: 80), spacing: 8)], spacing: 8) {
      ForEach(model.soundPresets, id: \.self) { preset in
        let selected = model.soundOn && model.soundPreset == preset.name
        Button { model.applySoundPreset(preset.name) } label: {
          VStack(spacing: 3) {
            ZStack {
              LinearGradient(colors: StudioSoundText.colors(preset.style), startPoint: .topLeading, endPoint: .bottomTrailing)
              Image(systemName: StudioSoundText.symbol(preset.style))
                .font(.system(size: 15))
                .foregroundStyle(.white.opacity(0.9))
                .shadow(color: .black.opacity(0.3), radius: 1)
              if !preset.builtIn {
                Image(systemName: "person.fill").font(.system(size: 7)).foregroundStyle(.white.opacity(0.85))
                  .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing).padding(4)
              }
            }
            .frame(height: 38)
            .clipShape(RoundedRectangle(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.accentColor.opacity(selected ? 1 : 0), lineWidth: 2))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(selected ? 0 : 0.12), lineWidth: 1))
            Text(preset.name).font(.caption2).lineLimit(1).foregroundStyle(selected ? .primary : .secondary)
          }
        }
        .buttonStyle(.plain)
        .help(preset.builtIn ? preset.name : "\(preset.name) (yours)")
        .studioChoice(preset.builtIn ? "\(preset.name) sound" : "\(preset.name) sound, yours", selected: selected)
        .contextMenu {
          if !preset.builtIn {
            Button("Delete “\(preset.name)”", role: .destructive) { model.deleteSoundPreset(preset.name) }
          }
        }
      }
    }
  }

  private var describeField: some View {
    VStack(alignment: .leading, spacing: 4) {
      HStack(spacing: 6) {
        TextField("Describe it: chill lo-fi in A minor, no drums", text: $text)
          .textFieldStyle(.roundedBorder)
          .onSubmit(send)
          .disabled(model.describingSound)
          .accessibilityLabel("Describe the sound")
        if model.describingSound {
          ProgressView().controlSize(.small).frame(width: 18)
        } else {
          Button(action: send) { Image(systemName: "arrow.up.circle.fill").font(.system(size: 17)) }
            .buttonStyle(.plain)
            .foregroundStyle(text.isEmpty ? Color.secondary : Color.accentColor)
            .disabled(text.isEmpty)
            .help("Change the sound as described (Return)")
            .accessibilityLabel("Change the sound as described")
        }
      }
      if model.describingSound {
        Text("Reading…").font(.caption).foregroundStyle(.secondary)
      } else if let described = model.describedSound {
        if !described.understood.isEmpty {
          Text((described.byModel ? "On-device model: " : "") + described.understood.joined(separator: " · "))
            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        if !described.unknown.isEmpty {
          Text("Not understood: " + described.unknown.joined(separator: ", "))
            .font(.caption).foregroundStyle(.orange).fixedSize(horizontal: false, vertical: true)
        }
        if described.understood.isEmpty && described.unknown.isEmpty {
          Text("Nothing to change").font(.caption).foregroundStyle(.secondary)
        }
      }
    }
  }

  private func send() {
    guard !text.isEmpty, !model.describingSound else { return }
    model.describeSound(text)
    text = ""
  }

  /// What's playing: style, tempo and key, and whether the mix is being made.
  @ViewBuilder private var status: some View {
    HStack(spacing: 6) {
      if let lane = model.sound?.lane, model.sound?.music == true {
        Text("\(StudioSoundText.choice(lane.style)) · \(Int(lane.tempo.rounded())) BPM · \(lane.key)")
          .font(.caption).foregroundStyle(.secondary).lineLimit(1)
      } else {
        Text("Effects and voice only").font(.caption).foregroundStyle(.secondary)
      }
      Spacer()
      if model.soundRendering {
        ProgressView().controlSize(.mini)
        Text("Mixing…").font(.caption).foregroundStyle(.secondary)
      }
      Button(action: model.reroll) { Image(systemName: "dice") }
        .buttonStyle(.borderless)
        .help("Another take: a new melody and patterns with the same settings")
        .accessibilityLabel("Another take")
        .disabled(model.sound?.music != true)
    }
    if let error = model.soundError {
      Text(error).font(.caption).foregroundStyle(.red).fixedSize(horizontal: false, vertical: true)
    }
  }

  @ViewBuilder private var reference: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let reference = model.reference {
        HStack(spacing: 6) {
          Image(systemName: "music.note.list").foregroundStyle(.secondary)
          VStack(alignment: .leading, spacing: 1) {
            Text("Like “\(reference.name)”").font(.callout).lineLimit(1)
            Text(reference.summary).font(.caption).foregroundStyle(.secondary).lineLimit(1)
          }
          Spacer()
          Button(action: model.forgetReference) { Image(systemName: "xmark.circle.fill") }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .help("Stop making the music like this song")
            .accessibilityLabel("Stop making the music like \(reference.name)")
        }
        HStack(spacing: 6) {
          if let m = model.sound?.match {
            Text("\(Int((m.score * 100).rounded()))% alike").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
              .help(String(format: "Tempo %.0f%% · key %.0f%% · chords %.0f%% · groove %.0f%% · tone %.0f%%",
                           m.tempo * 100, m.key * 100, m.harmony * 100, m.groove * 100, m.tone * 100))
          } else if model.soundRendering {
            Text("Comparing…").font(.caption).foregroundStyle(.secondary)
          }
          Spacer()
          Button(action: model.matchReference) {
            if case let .matching(progress) = model.soundTask {
              HStack(spacing: 4) {
                ProgressView(value: max(0.05, progress)).progressViewStyle(.circular).controlSize(.mini)
                Text("Trying \(min(6, Int(progress * 6) + 1)) of 6").monospacedDigit()
              }
            } else {
              Label("Closest of 6", systemImage: "scope")
            }
          }
          .disabled(model.soundTask != nil)
          .help("Make six takes and keep the one most like the song")
        }
        .controlSize(.small)
      } else {
        Button(action: model.chooseReference) {
          if model.soundTask == .reading {
            HStack(spacing: 4) {
              ProgressView().controlSize(.mini)
              Text("Reading the song…")
            }
          } else {
            Label("Make It Like a Song…", systemImage: "music.note.list")
          }
        }
        .controlSize(.small)
        .disabled(model.soundTask != nil)
        .help("Choose a song you like: the music takes its tempo, key, chords and groove, never its melody")
      }
    }
  }

  @ViewBuilder private var saveRow: some View {
    if saving {
      HStack(spacing: 6) {
        TextField("Preset name", text: $name)
          .textFieldStyle(.roundedBorder)
          .focused($nameFocused)
          .onSubmit(save)
        Button("Save", action: save).disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
        Button("Cancel") { saving = false }
      }
      .controlSize(.small)
      .onAppear { nameFocused = true }
    } else {
      HStack {
        Spacer()
        Button("Save as Preset…") {
          name = model.soundPreset.map { "\($0) (mine)" } ?? ""
          saving = true
        }
        .controlSize(.small)
      }
    }
  }

  private func save() {
    let trimmed = name.trimmingCharacters(in: .whitespaces)
    guard !trimmed.isEmpty else { return }
    model.saveSoundPreset(trimmed)
    saving = false
  }

  @ViewBuilder private func control(_ prop: StudioEnvProp) -> some View {
    switch prop.kind {
    case "number":
      StudioSlider(label: StudioSoundText.label(prop), value: model.soundNumber(prop), range: prop.min...prop.max,
                   shown: StudioSoundText.shown(prop, model.soundNumber(prop).wrappedValue),
                   reset: prop.path == "music.seed" ? nil : prop.reset?.number, about: prop.about)
    case "toggle":
      Toggle(StudioSoundText.label(prop), isOn: model.soundToggle(prop.path)).font(.callout)
    case "choice":
      Picker(StudioSoundText.label(prop), selection: model.soundChoice(prop)) {
        ForEach(prop.choices, id: \.self) { choice in
          Text(StudioSoundText.choice(choice)).tag(choice)
        }
      }
      .font(.callout)
      .help(prop.about.prefix(1).uppercased() + prop.about.dropFirst())
    default:
      EmptyView()
    }
  }
}

/// The selected sound on the timeline: its level, pitch, speed, fades and loop.
struct StudioClipInspector: View {
  @ObservedObject var model: StudioModel
  let index: Int

  var body: some View {
    let name = model.clips[index]["name"]?.string ?? "Sound"
    let at = model.clipNumber(index, "atMs"), length = model.clipNumber(index, "lengthMs")
    VStack(alignment: .leading, spacing: 10) {
      HStack {
        Text("Selected sound").font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary).textCase(.uppercase)
        Spacer()
        Button { model.selectedClip = nil } label: { Image(systemName: "xmark") }
          .buttonStyle(.borderless).help("Deselect (Esc)").accessibilityLabel("Deselect the sound")
      }
      Text("\(name) · \(clock(at)) – \(clock(at + length))")
        .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
      if model.clipMissing(index) {
        StudioErrorBanner(text: "Its file is gone from where it was laid from, so the mix leaves it out.")
      }
      slider("Level", "gainDb", -24...12, reset: 0) { String(format: "%+.0f dB", $0) }
      slider("Pitch", "pitch", -12...12, reset: 0) { String(format: "%+.0f st", $0) }
      slider("Speed", "rate", 0.25...4, reset: 1) { String(format: "%.2f×", $0) }
      slider("Fade in", "fadeInMs", 0...4000, reset: 0) { String(format: "%.1f s", $0 / 1000) }
      slider("Fade out", "fadeOutMs", 0...4000, reset: 0) { String(format: "%.1f s", $0 / 1000) }
      slider("Reverb", "reverb", 0...1, reset: 0) { "\(Int(($0 * 100).rounded()))%" }
      HStack {
        toggle("Loop", "looped")
        toggle("Reverse", "reverse")
        toggle("On the beat", "onBeat")
      }
      HStack {
        Button("Go to It") { model.seek(at) }
          .help("Move the playhead to where it starts")
        if let path = model.clips[index]["path"]?.string, !model.clipMissing(index) {
          Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)]) }
        }
        Spacer()
        Button("Delete", role: .destructive) { model.removeSelectedClip() }
          .help("Take it off the timeline (⌫)")
      }
      .controlSize(.small)
    }
  }

  private func slider(_ label: String, _ key: String, _ range: ClosedRange<Double>, reset: Double,
                      shown: @escaping (Double) -> String) -> some View {
    let value = model.clipNumber(index, key)
    return StudioSlider(label: label, value: Binding(get: { value }, set: { model.editClip(index, key, .number($0)) }),
                        range: range, shown: shown(value), reset: reset)
  }

  private func toggle(_ label: String, _ key: String) -> some View {
    Toggle(label, isOn: Binding(get: { model.clipBool(index, key) }, set: { model.editClip(index, key, .bool($0)) }))
      .toggleStyle(.checkbox).font(.callout)
  }
}

// MARK: - Timeline lane

/// Sections, bar lines and hits of the music, and the sounds laid on the timeline.
struct StudioSoundLane: View {
  @ObservedObject var model: StudioModel
  let width: CGFloat
  let height: CGFloat
  @State private var drag: (index: Int, at: Double, length: Double)?

  var body: some View {
    let x = { (t: Double) -> CGFloat in CGFloat(t / model.span) * width }
    ZStack(alignment: .topLeading) {
      RoundedRectangle(cornerRadius: 6).fill(Color.secondary.opacity(0.08))
      Canvas { ctx, size in
        guard let lane = model.sound?.lane else { return }
        for s in lane.sections {
          let rect = CGRect(x: x(s.startMs), y: 0, width: max(1, x(s.endMs) - x(s.startMs)), height: size.height)
          let color = StudioSoundText.sectionColor(s.kind)
          ctx.fill(Path(roundedRect: rect.insetBy(dx: 0.5, dy: 1), cornerRadius: 4), with: .color(color.opacity(0.22 + 0.12 * Double(s.level))))
          if rect.width > 34 {
            ctx.draw(Text(s.kind.capitalized).font(.system(size: 9, weight: .semibold)).foregroundColor(.white.opacity(0.9)),
                     at: CGPoint(x: rect.minX + 5, y: 3), anchor: .topLeading)
          }
        }
        for bar in lane.bars {
          ctx.fill(Path(CGRect(x: x(bar), y: size.height - 5, width: 1, height: 5)), with: .color(.primary.opacity(0.25)))
        }
        for hit in lane.hits {
          guard let t = hit.first?.number else { continue }
          let kind = hit.count > 1 ? hit[1].string ?? "" : ""
          let big = ["riser", "impact", "fall"].contains(kind)
          let px = x(t)
          let r: CGFloat = big ? 3 : 1.5
          ctx.fill(Path(ellipseIn: CGRect(x: px - r, y: size.height - 12 - r, width: r * 2, height: r * 2)),
                   with: .color(.white.opacity(big ? 0.9 : 0.55)))
        }
      }
      .allowsHitTesting(false)
      ForEach(Array(model.clips.enumerated()), id: \.offset) { index, clip in
        clipBlock(index: index, clip: clip, x: x)
      }
      if model.soundRendering {
        HStack(spacing: 4) {
          ProgressView().controlSize(.mini)
          Text("Mixing…").font(.system(size: 9)).foregroundStyle(.secondary)
        }
        .padding(.horizontal, 5)
        .padding(.vertical, 2)
        .background(.regularMaterial, in: Capsule())
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.top, 3)
        .padding(.trailing, 4)
        .allowsHitTesting(false)
      }
    }
    .frame(width: width, height: height)
    .overlay(alignment: .leading) {
      if model.sound == nil, model.clips.isEmpty {
        Text("Sound").font(.system(size: 9, weight: .medium)).foregroundStyle(.tertiary).padding(.leading, 6)
      }
    }
  }

  private func clipBlock(index: Int, clip: JSONValue, x: @escaping (Double) -> CGFloat) -> some View {
    let dragged = drag.flatMap { $0.index == index ? $0 : nil }
    let at = dragged?.at ?? (clip["atMs"]?.number ?? 0)
    let length = dragged?.length ?? (clip["lengthMs"]?.number ?? 0)
    let left = x(at), right = x(min(model.span, at + length))
    let selected = model.selectedClip == index
    return RoundedRectangle(cornerRadius: 4)
      .fill(Color.orange.opacity(0.85))
      .overlay(RoundedRectangle(cornerRadius: 4).strokeBorder(Color.white.opacity(selected ? 0.95 : 0), lineWidth: 2))
      .overlay(alignment: .leading) {
        Text(clip["name"]?.string ?? "")
          .font(.system(size: 9, weight: .semibold)).foregroundStyle(.white).lineLimit(1).padding(.leading, 5)
      }
      .frame(width: max(6, right - left), height: height * 0.55)
      .offset(x: left, y: height * 0.4)
      .overlay(alignment: .trailing) {
        // Its end: drag to lengthen (looped) or shorten.
        Color.clear.frame(width: 7).contentShape(Rectangle()).studioCursor(.resizeLeftRight)
      }
      .help("\(clip["name"]?.string ?? "Sound") · drag to move, drag its end to lengthen (looped) or shorten")
      .accessibilityElement()
      .accessibilityLabel("Sound \(clip["name"]?.string ?? ""), \(clock(at)) to \(clock(at + length))")
      .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
      .accessibilityAction { model.selectedClip = index; model.selected = nil }
      .accessibilityAction(named: "Delete") { model.selectedClip = index; model.removeSelectedClip() }
      .gesture(
        DragGesture(minimumDistance: 2)
          .onChanged { value in
            let dt = Double(value.translation.width / max(1, width)) * model.span
            let start = clip["atMs"]?.number ?? 0, full = clip["lengthMs"]?.number ?? 0
            if value.startLocation.x > max(6, right - left) - 7 {
              drag = (index, start, max(50, min(model.span - start, full + dt)))
            } else {
              drag = (index, min(model.span - 100, max(0, start + dt)), full)
            }
            model.selectedClip = index
            model.selected = nil
          }
          .onEnded { _ in
            if let drag { model.moveClip(drag.index, to: drag.at, length: drag.length) }
            drag = nil
          }
      )
      .onTapGesture {
        model.selectedClip = index
        model.selected = nil
      }
  }
}
