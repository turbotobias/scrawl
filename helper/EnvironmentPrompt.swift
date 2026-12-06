import Foundation
#if canImport(FoundationModels)
import FoundationModels
#endif

// `scrawl-helper describe-environment INPUT.json`: what to change in a Studio environment for a
// request in plain words, by Apple's on-device model. Scrawl reads the words it knows itself
// (src/studio/describe.rs) and asks this only for the rest. INPUT holds the `prompt`, the current
// `environment`, its `properties` (path, about, kind, range or choices) and the `presets`' names.
// Prints `{"changes": {...}}` (only what to change, nested by section) or `{"error": "..."}`.

enum EnvironmentPrompt {
  static func run(input url: URL) async -> [String: Any] {
    guard let data = try? Data(contentsOf: url),
          let input = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
          let prompt = input["prompt"] as? String,
          let properties = input["properties"] as? [[String: Any]]
    else { return ["error": "Unreadable input"] }
    let current = (input["current"] ?? input["environment"]).flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys]) }
      .flatMap { String(data: $0, encoding: .utf8) } ?? "{}"
    let presets = input["presets"] as? [String] ?? []
    let about = input["instructions"] as? String ?? """
      You set up the 3D scene around a screen recording in a video editor: the device the \
      recording plays on, where it stands, the camera, the light, the world around it and the \
      finish.
      """
    #if canImport(FoundationModels)
    if #available(macOS 26, *) {
      return await ask(prompt: prompt, about: about, current: current, properties: properties, presets: presets)
    }
    #endif
    return ["error": "The on-device model needs macOS 26 with Apple Intelligence"]
  }

  #if canImport(FoundationModels)
  @available(macOS 26, *)
  static func ask(prompt: String, about: String, current: String, properties: [[String: Any]], presets: [String]) async -> [String: Any] {
    switch SystemLanguageModel.default.availability {
    case .available: break
    case .unavailable(.appleIntelligenceNotEnabled): return ["error": "Apple Intelligence is off"]
    case .unavailable(.modelNotReady): return ["error": "The on-device model is still downloading"]
    case .unavailable: return ["error": "This Mac has no on-device model"]
    }
    do {
      let schema = try GenerationSchema(root: root(properties: properties, presets: presets), dependencies: [])
      let session = LanguageModelSession(instructions: """
        \(about) Answer a request with only the settings it asks to change; leave out everything \
        else. Colours are #rrggbb. The settings now: \(current)
        """)
      let response = try await session.respond(to: prompt, schema: schema, includeSchemaInPrompt: true)
      guard let json = response.content.jsonString.data(using: .utf8),
            let changes = try JSONSerialization.jsonObject(with: json) as? [String: Any]
      else { return ["error": "The model gave no settings"] }
      return ["changes": changes]
    } catch {
      return ["error": "\(error)"]
    }
  }

  /// Every property, optional, grouped by section (`device`, `light`, …) as the paths have them.
  @available(macOS 26, *)
  static func root(properties: [[String: Any]], presets: [String]) throws -> DynamicGenerationSchema {
    var sections: [String: [DynamicGenerationSchema.Property]] = [:]
    var order: [String] = []
    for property in properties {
      guard let path = property["path"] as? String, let kind = property["kind"] as? String else { continue }
      let parts = path.split(separator: ".", maxSplits: 1).map(String.init)
      guard parts.count == 2 else { continue }
      var about = property["about"] as? String
      let schema: DynamicGenerationSchema
      switch kind {
      case "number":
        let lo = property["min"] as? Double ?? 0, hi = property["max"] as? Double ?? 1
        schema = DynamicGenerationSchema(type: Double.self, guides: [.range(lo...max(lo, hi))])
      case "color":
        // The model takes no pattern guide here: the format is in the description.
        schema = DynamicGenerationSchema(type: String.self)
        about = (about ?? "") + " (#rrggbb)"
      case "toggle":
        schema = DynamicGenerationSchema(type: Bool.self)
      case "choice":
        schema = DynamicGenerationSchema(name: path.replacingOccurrences(of: ".", with: "_"), anyOf: property["choices"] as? [String] ?? [])
      default:
        continue
      }
      if sections[parts[0]] == nil { order.append(parts[0]) }
      sections[parts[0], default: []].append(.init(name: parts[1], description: about, schema: schema, isOptional: true))
    }
    // No presets to pick: Scrawl reads their names itself, and the model picked ill-fitting ones.
    _ = presets
    var top: [DynamicGenerationSchema.Property] = []
    for name in order {
      top.append(.init(name: name, schema: DynamicGenerationSchema(name: name, properties: sections[name] ?? []), isOptional: true))
    }
    return DynamicGenerationSchema(name: "Changes", description: "Only the settings to change", properties: top)
  }
  #endif
}
