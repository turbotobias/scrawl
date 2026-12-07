import AppKit
import SwiftUI

// Studio's Environment section: the 3D surroundings of the recording (src/studio/environment.rs).
// Scrawl sends every property's path, kind and range in `init.environment`, and with each state
// the presets and the one the settings match. The controls change `settings.environment` like any
// other setting; a preset, a saved preset and a description are their own ops, and a description
// answers with `described` (what was understood, and what wasn't).

/// A JSON value as Scrawl sent it, kept whole so the settings go back unchanged.
enum JSONValue: Codable, Hashable {
  case null
  case bool(Bool)
  case number(Double)
  case string(String)
  case array([JSONValue])
  case object([String: JSONValue])

  init(from decoder: Decoder) throws {
    let c = try decoder.singleValueContainer()
    if c.decodeNil() {
      self = .null
    } else if let b = try? c.decode(Bool.self) {
      self = .bool(b)
    } else if let n = try? c.decode(Double.self) {
      self = .number(n)
    } else if let s = try? c.decode(String.self) {
      self = .string(s)
    } else if let a = try? c.decode([JSONValue].self) {
      self = .array(a)
    } else {
      self = .object(try c.decode([String: JSONValue].self))
    }
  }

  func encode(to encoder: Encoder) throws {
    var c = encoder.singleValueContainer()
    switch self {
    case .null: try c.encodeNil()
    case let .bool(b): try c.encode(b)
    case let .number(n): try c.encode(n)
    case let .string(s): try c.encode(s)
    case let .array(a): try c.encode(a)
    case let .object(o): try c.encode(o)
    }
  }

  /// The value at a dotted path (`light.key`).
  subscript(path: String) -> JSONValue? {
    get {
      var value: JSONValue? = self
      for key in path.split(separator: ".") {
        guard case let .object(o)? = value else { return nil }
        value = o[String(key)]
      }
      return value
    }
    set {
      let keys = path.split(separator: ".").map(String.init)
      guard let newValue, !keys.isEmpty else { return }
      self = Self.setting(self, keys[...], newValue)
    }
  }

  private static func setting(_ value: JSONValue, _ keys: ArraySlice<String>, _ new: JSONValue) -> JSONValue {
    guard let key = keys.first else { return new }
    var o: [String: JSONValue] = [:]
    if case let .object(existing) = value { o = existing }
    o[key] = setting(o[key] ?? .null, keys.dropFirst(), new)
    return .object(o)
  }

  var number: Double? { if case let .number(n) = self { n } else { nil } }
  var string: String? { if case let .string(s) = self { s } else { nil } }
  var bool: Bool? { if case let .bool(b) = self { b } else { nil } }
}

/// One environment property, as `studio::environment::schema` describes it.
struct StudioEnvProp: Hashable {
  var path: String
  var about: String
  var kind: String
  var min: Double
  var max: Double
  var choices: [String]
  /// For a choice from the look catalogue: each one's name, and who made it ("" for ours).
  var labels: [String]
  var credits: [String]
  /// For a catalogue choice: "by …, from Poly Haven (CC0 1.0)", its page, its source's support page.
  var bylines: [String]
  var pages: [String]
  var supports: [String]
  /// Its default, for putting it back.
  var reset: JSONValue?

  init?(_ o: [String: Any]) {
    guard let path = o["path"] as? String, let kind = o["kind"] as? String else { return nil }
    self.path = path
    self.kind = kind
    about = o["about"] as? String ?? ""
    min = o["min"] as? Double ?? 0
    max = o["max"] as? Double ?? 1
    choices = o["choices"] as? [String] ?? []
    labels = o["labels"] as? [String] ?? []
    credits = o["credits"] as? [String] ?? []
    bylines = o["bylines"] as? [String] ?? []
    pages = o["pages"] as? [String] ?? []
    supports = o["supports"] as? [String] ?? []
    reset = JSONValue(any: o["default"])
  }

  /// A choice as the picker shows it: "Small studio · Poly Haven".
  func shown(choice: String) -> String {
    guard let i = choices.firstIndex(of: choice), i < labels.count else { return StudioEnvironmentSection.choiceLabel(choice) }
    let credit = i < credits.count ? credits[i] : ""
    return credit.isEmpty ? labels[i] : "\(labels[i]) · \(credit)"
  }

  var section: String { String(path.split(separator: ".").first ?? "") }
  var label: String { Self.labels[path] ?? path }

  static let labels: [String: String] = [
    "device.kind": "Device", "device.color": "Color", "device.bezel": "Bezel", "device.depth": "Thickness",
    "device.corners": "Corners", "device.gloss": "Screen gloss",
    "place.tilt": "Tilt", "place.turn": "Turn", "place.roll": "Roll", "place.size": "Size in frame", "place.lift": "Lift",
    "camera.fov": "Lens", "camera.orbit": "Orbit", "camera.height": "Height", "camera.motion": "Motion",
    "camera.amount": "Motion amount", "camera.zooms": "Zooms in 3D", "camera.focus": "Depth of field",
    "light.direction": "Direction", "light.height": "Height", "light.key": "Key light", "light.color": "Key color",
    "light.fill": "Fill", "light.rim": "Rim", "light.rimColor": "Rim color", "light.ambient": "Ambient",
    "light.glow": "Screen glow", "light.softness": "Shadow softness",
    "world.top": "Sky", "world.bottom": "Horizon", "world.floorOn": "Floor", "world.floor": "Floor color",
    "world.reflect": "Reflection", "world.rough": "Floor roughness", "world.grid": "Grid", "world.gridColor": "Grid color",
    "world.fog": "Fog", "world.particles": "Particles", "world.particleColor": "Particle color",
    "world.particleSize": "Particle size", "world.sky": "Light", "world.reach": "Floor reach",
    "world.hills": "Hills", "world.sun": "Sun in the sky",
    "world.blur": "Sky blur", "world.scale": "Pattern size", "finish.tone": "Tone curve", "world.surface": "Surface",
    "finish.exposure": "Exposure", "finish.bloom": "Bloom", "finish.vignette": "Vignette", "finish.grain": "Grain",
  ]

  static let sections: [(key: String, title: String)] = [
    ("device", "Device"), ("place", "Placement"), ("camera", "Camera"), ("light", "Light"), ("world", "World"), ("finish", "Finish"),
  ]

  /// The value as the inspector shows it.
  func shown(_ v: Double) -> String {
    switch path {
    case "place.tilt", "place.turn", "place.roll", "camera.orbit", "camera.height", "light.direction", "light.height":
      return "\(Int(v.rounded()))°"
    case "camera.fov":
      // As a full-frame lens: 24 mm high.
      return "\(Int((12 / tan(v / 2 * .pi / 180)).rounded())) mm"
    case "finish.exposure":
      return String(format: "%+.1f EV", v)
    default:
      return max - min <= 1.001 ? "\(Int((v * 100).rounded()))%" : String(format: "%.2f", v)
    }
  }
}

struct StudioPreset: Decodable, Hashable {
  var name: String
  var builtIn: Bool
  var colors: [String]
  var device: String?
}

extension Color {
  init(hex: String) {
    let s = hex.trimmingCharacters(in: CharacterSet(charactersIn: "#"))
    let v = UInt32(s, radix: 16) ?? 0
    self.init(.sRGB, red: Double((v >> 16) & 0xff) / 255, green: Double((v >> 8) & 0xff) / 255, blue: Double(v & 0xff) / 255)
  }

  var hex: String {
    guard let c = NSColor(self).usingColorSpace(.sRGB) else { return "#000000" }
    func byte(_ x: CGFloat) -> Int { Int((Swift.max(0, Swift.min(1, x)) * 255).rounded()) }
    return String(format: "#%02x%02x%02x", byte(c.redComponent), byte(c.greenComponent), byte(c.blueComponent))
  }
}

extension StudioModel {
  var environmentOn: Bool { settings.environment["on"]?.bool ?? false }

  func env(_ path: String) -> JSONValue? { settings.environment[path] }

  func setEnv(_ path: String, _ value: JSONValue) {
    settings.environment[path] = value
  }

  func number(_ prop: StudioEnvProp) -> Binding<Double> {
    Binding(get: { self.env(prop.path)?.number ?? prop.min },
            set: { self.setEnv(prop.path, .number(Swift.min(prop.max, Swift.max(prop.min, $0)))) })
  }

  func color(_ prop: StudioEnvProp) -> Binding<Color> {
    Binding(get: { Color(hex: self.env(prop.path)?.string ?? "#000000") },
            set: { self.setEnv(prop.path, .string($0.hex)) })
  }

  func toggle(_ path: String) -> Binding<Bool> {
    Binding(get: { self.env(path)?.bool ?? false }, set: { self.setEnv(path, .bool($0)) })
  }

  func choice(_ prop: StudioEnvProp) -> Binding<String> {
    Binding(get: { self.env(prop.path)?.string ?? prop.choices.first ?? "" }, set: { self.setEnv(prop.path, .string($0)) })
  }

  func applyPreset(_ name: String) { request("preset", ["name": name]) }

  /// An equirectangular HDR photograph of the person's own to light the world with.
  func chooseSky() {
    let panel = NSOpenPanel()
    panel.allowedContentTypes = [.init(filenameExtension: "hdr"), .init(filenameExtension: "exr")].compactMap { $0 }
    panel.allowsMultipleSelection = false
    panel.message = "Choose a sky: an equirectangular .hdr or .exr, twice as wide as it is tall. It lights the world, its sun casts the shadows, and it fills the background."
    panel.prompt = "Light With It"
    guard panel.runModal() == .OK, let url = panel.url else { return }
    fetchingLooks.insert("own")
    request("sky", ["path": url.path])
  }

  func forgetSky() { request("sky", [:]) }
  func savePreset(_ name: String) { request("savePreset", ["name": name]) }
  func deletePreset(_ name: String) { request("deletePreset", ["name": name]) }

  func describe(_ text: String) {
    let text = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !text.isEmpty else { return }
    describing = true
    described = nil
    request("describe", ["text": text])
  }

  /// `described` from Scrawl: what a description changed.
  func receiveDescribed(_ object: [String: Any]) {
    describing = false
    let understood = object["understood"] as? [String] ?? []
    let unknown = object["unknown"] as? [String] ?? []
    let byModel = (object["by"] as? String) == "model"
    // The model's changes come as paths (`light.key`): shown by their names.
    let labels = understood.map { item in envProps.first { $0.path == item }?.label.lowercased() ?? item }
    described = StudioDescribed(understood: labels, unknown: unknown, byModel: byModel)
  }

  /// Dragging the preview turns the camera around the device.
  func orbit(from start: (orbit: Double, height: Double), by translation: CGSize) {
    setEnv("camera.orbit", .number(Swift.max(-80, Swift.min(80, start.orbit - translation.width * 0.3))))
    setEnv("camera.height", .number(Swift.max(-15, Swift.min(70, start.height + translation.height * 0.2))))
  }
}

struct StudioDescribed: Equatable {
  var understood: [String]
  var unknown: [String]
  var byModel: Bool
}

struct StudioEnvironmentSection: View {
  @ObservedObject var model: StudioModel
  @State private var text = ""
  @State private var saving = false
  @State private var name = ""
  @FocusState private var nameFocused: Bool
  /// The sections shown open; `SCRAWL_STUDIO_RENDER_OPEN=light,world` opens some for checking
  /// with `scrawl studio B --render P`.
  @State private var open: Set<String> = Set(
    (ProcessInfo.processInfo.environment["SCRAWL_STUDIO_RENDER_OPEN"] ?? "").split(separator: ",").map(String.init))

  var body: some View {
    InspectorSection(title: "Environment", id: "environment", summary: summary) {
      Toggle("3D scene", isOn: model.toggle("on")).toggleStyle(.switch).controlSize(.mini).labelsHidden()
        .help("Put the recording on a device in a 3D scene")
        .accessibilityLabel("3D scene")
    } content: {
      presets
      describeField
      if model.environmentOn {
        saveRow
        ForEach(StudioEnvProp.sections, id: \.key) { section in
          let props = model.envProps.filter { $0.section == section.key }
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
        Text("Drag the preview to turn the camera.").font(.caption).foregroundStyle(.secondary)
      }
    }
  }

  private var summary: String {
    guard model.environmentOn else { return "Off" }
    return model.preset ?? "Your own"
  }

  private var presets: some View {
    LazyVGrid(columns: [GridItem(.adaptive(minimum: 62, maximum: 80), spacing: 8)], spacing: 8) {
      ForEach(model.presets, id: \.self) { preset in
        let selected = model.preset == preset.name
        Button { model.applyPreset(preset.name) } label: {
          VStack(spacing: 3) {
            tile(preset)
              .frame(height: 38)
              .clipShape(RoundedRectangle(cornerRadius: 6))
              .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.accentColor.opacity(selected ? 1 : 0), lineWidth: 2))
              .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(selected ? 0 : 0.12), lineWidth: 1))
            Text(preset.name).font(.caption2).lineLimit(1).foregroundStyle(selected ? .primary : .secondary)
          }
        }
        .buttonStyle(.plain)
        .help(preset.builtIn ? preset.name : "\(preset.name) (yours)")
        .studioChoice(preset.builtIn ? "\(preset.name) look" : "\(preset.name) look, yours", selected: selected)
        .contextMenu {
          if !preset.builtIn {
            Button("Delete “\(preset.name)”", role: .destructive) { model.deletePreset(preset.name) }
          }
        }
      }
    }
  }

  @ViewBuilder private func tile(_ preset: StudioPreset) -> some View {
    let colors = preset.colors.map(Color.init(hex:))
    if preset.device == nil {
      // Flat: the wallpaper frame.
      ZStack {
        LinearGradient(colors: colors, startPoint: .topLeading, endPoint: .bottomTrailing)
        RoundedRectangle(cornerRadius: 2).fill(.black.opacity(0.55)).padding(.horizontal, 12).padding(.vertical, 9)
      }
    } else {
      ZStack(alignment: .bottom) {
        LinearGradient(colors: [colors.first ?? .gray, colors.count > 1 ? colors[1] : .gray], startPoint: .top, endPoint: .bottom)
        Rectangle().fill(colors.last ?? .gray).frame(height: 11)
        let dark = Self.luma(preset.colors.count > 1 ? preset.colors[1] : "#808080") < 0.4
        Image(systemName: Self.symbol(preset.device ?? ""))
          .font(.system(size: 15, weight: .regular))
          .foregroundStyle(dark ? Color.white.opacity(0.85) : Color.black.opacity(0.7))
          .shadow(color: (dark ? Color.black : Color.white).opacity(0.3), radius: 1)
          .padding(.bottom, 6)
      }
    }
  }

  static func luma(_ hex: String) -> Double {
    let v = UInt32(hex.trimmingCharacters(in: CharacterSet(charactersIn: "#")), radix: 16) ?? 0
    return (0.2126 * Double((v >> 16) & 0xff) + 0.7152 * Double((v >> 8) & 0xff) + 0.0722 * Double(v & 0xff)) / 255
  }

  static func symbol(_ kind: String) -> String {
    switch kind {
    case "display": "display"
    case "laptop": "laptopcomputer"
    case "phone": "iphone"
    case "tablet": "ipad.landscape"
    default: "rectangle.fill"
    }
  }

  private var describeField: some View {
    VStack(alignment: .leading, spacing: 4) {
      HStack(spacing: 6) {
        TextField("Describe it: a laptop on a walnut desk, warm light", text: $text)
          .textFieldStyle(.roundedBorder)
          .onSubmit(send)
          .disabled(model.describing)
          .accessibilityLabel("Describe the environment")
        if model.describing {
          ProgressView().controlSize(.small).frame(width: 18)
        } else {
          Button(action: send) { Image(systemName: "arrow.up.circle.fill").font(.system(size: 17)) }
            .buttonStyle(.plain)
            .foregroundStyle(text.isEmpty ? Color.secondary : Color.accentColor)
            .disabled(text.isEmpty)
            .help("Change the environment as described (Return)")
            .accessibilityLabel("Change the environment as described")
        }
      }
      if model.describing {
        Text("Reading…").font(.caption).foregroundStyle(.secondary)
      } else if let described = model.described {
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
    guard !text.isEmpty, !model.describing else { return }
    model.describe(text)
    text = ""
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
          name = model.preset.flatMap { $0 == "Flat" ? nil : "\($0) (mine)" } ?? ""
          saving = true
        }
        .controlSize(.small)
      }
    }
  }

  private func save() {
    let trimmed = name.trimmingCharacters(in: .whitespaces)
    guard !trimmed.isEmpty else { return }
    model.savePreset(trimmed)
    saving = false
  }

  @ViewBuilder private func control(_ prop: StudioEnvProp) -> some View {
    switch prop.kind {
    case "number":
      StudioSlider(label: prop.label, value: model.number(prop), range: prop.min...prop.max,
                   shown: prop.shown(model.number(prop).wrappedValue), reset: prop.reset?.number, about: prop.about)
    case "color":
      ColorPicker(prop.label, selection: model.color(prop), supportsOpacity: false).font(.callout)
        .contextMenu {
          if let hex = prop.reset?.string { Button("Reset \(prop.label)") { model.setEnv(prop.path, .string(hex)) } }
        }
    case "toggle":
      Toggle(prop.label, isOn: model.toggle(prop.path)).font(.callout)
    case "choice" where prop.path == "device.kind":
      Picker("Device", selection: model.choice(prop)) {
        ForEach(prop.choices, id: \.self) { kind in
          Image(systemName: Self.symbol(kind)).help(kind.capitalized).tag(kind)
            .accessibilityLabel(kind.capitalized)
        }
      }
      .pickerStyle(.segmented)
      .labelsHidden()
    case "choice" where !prop.labels.isEmpty:
      // A sky or surface from the look catalogue: who made it beside its name, a spinner on the
      // row while it is fetched (painted meanwhile), and your own sky's file.
      let chosen = model.choice(prop).wrappedValue
      VStack(alignment: .leading, spacing: 4) {
        HStack(spacing: 6) {
          Picker(prop.label, selection: model.choice(prop)) {
            ForEach(prop.choices, id: \.self) { choice in
              Text(prop.shown(choice: choice)).tag(choice)
            }
          }
          if model.fetchingLooks.contains(chosen) {
            ProgressView().controlSize(.small).help("Fetching \(prop.shown(choice: chosen)); painted until it is here")
          }
        }
        if prop.path == "world.sky" {
          HStack(spacing: 8) {
            Button(chosen == "own" ? "Another sky…" : "Your own sky…", action: model.chooseSky)
              .buttonStyle(.link)
            if chosen == "own" {
              Button("Forget it", action: model.forgetSky).buttonStyle(.link)
            }
            if model.fetchingLooks.contains("own") { ProgressView().controlSize(.small) }
          }
          .font(.caption)
        }
        if let i = prop.choices.firstIndex(of: chosen), i < prop.credits.count, !prop.credits[i].isEmpty {
          // The makers and where it's from (Poly Haven's terms 2.5, and their thanks), its page,
          // and their support page: lightly, and never as if Poly Haven made Scrawl.
          VStack(alignment: .leading, spacing: 2) {
            Text(i < prop.bylines.count && !prop.bylines[i].isEmpty
              ? prop.bylines[i].prefix(1).uppercased() + prop.bylines[i].dropFirst()
              : "From \(prop.credits[i]), CC0")
              .foregroundStyle(.tertiary)
              .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 10) {
              if i < prop.pages.count, let page = URL(string: prop.pages[i]) {
                Link("Its page", destination: page)
              }
              if i < prop.supports.count, let support = URL(string: prop.supports[i]) {
                Link("Support \(prop.credits[i])", destination: support)
              }
            }
          }
          .font(.caption2)
        }
      }
      .font(.callout)
      .help(prop.about.prefix(1).uppercased() + prop.about.dropFirst())
    case "choice":
      Picker(prop.label, selection: model.choice(prop)) {
        ForEach(prop.choices, id: \.self) { choice in
          Text(Self.choiceLabel(choice)).tag(choice)
        }
      }
      .font(.callout)
    default:
      EmptyView()
    }
  }

  static func choiceLabel(_ s: String) -> String {
    switch s {
    case "pushIn": "Push in"
    default: s.prefix(1).uppercased() + s.dropFirst()
    }
  }
}
