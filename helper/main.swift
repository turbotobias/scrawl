// scrawl-helper: the parts of Scrawl that need Swift-only Apple frameworks.
//
//   scrawl-helper devices                               cabled iPhones/iPads (USB registry) as JSON
//   scrawl-helper mirror --out FILE.mov [--device ID] [--microphone UID --microphone-name NAME | --no-microphone]
//                                                       live mirror window + native recording (JSON lines)
//   scrawl-helper transcribe FILE [--locale ID] [--vocabulary FILE]   SpeechAnalyzer transcript with word timings, names as context
//   scrawl-helper transcribe-stream [--locale ID] [--volatile [--fast]]   the same while recording: PCM on stdin, JSON lines (LiveTranscribe.swift)
//   scrawl-helper speech-model [--install] [--locale ID] the speech model's status; install it (JSON lines)
//   scrawl-helper parakeet FILE --model DIR [--vocabulary FILE]   a FluidAudio Parakeet model's transcript, names spelled (Parakeet.swift)
//   scrawl-helper parakeet --warm --model DIR            loads the model once so the Neural Engine has it compiled
//   scrawl-helper frames MOVIE --out-dir DIR (--every MS | --at MS,MS…) [--max-edge PX]
//   scrawl-helper audio MOVIE OUT.wav                   16 kHz mono PCM of every audio track, mixed
//   scrawl-helper probe MOVIE                           duration and video size
//   scrawl-helper shrink MOVIE --out FILE.mov [--max-edge PX] [--bitrate BPS]   HEVC copy, same timeline
//   scrawl-helper export PLAN.json                      shareable .mp4: crop/camera, burned-in ink, audio (Export.swift)
//   scrawl-helper sound PLAN.json --out MIX.wav [--analyze]   Studio's music, effects and voice, mixed (Sound.swift)
//   scrawl-helper film PLAN.json                        a film Scrawl Studio made, rendered (Film.swift)
//   scrawl-helper studio-app                            Scrawl Studio's desk (StudioApp.swift; the app itself inside Scrawl Studio.app)
//   scrawl-helper motion VIDEO                          how much the picture changes, 5 times a second (Story.swift)
//   scrawl-helper analyze-song FILE                     a song's tempo, key, chords, groove and energy (SoundAnalysis.swift)
//   scrawl-helper split-audio FILE --out-dir DIR        a song as drums, harmonic, bass, center and sides WAVs
//   scrawl-helper permissions                           what Scrawl has been granted, as JSON
//   scrawl-helper bluetooth-connect ADDRESS              bring a headset another device took back to this Mac (Bluetooth.swift)
//   scrawl-helper sck-probe [--watch SECONDS]           can this process capture with ScreenCaptureKit (ScreenProbe.swift)
//   scrawl-helper permission-panel --permission P [--from X,Y,W,H]   drag-to-allow card (PermissionPanel.swift)
//   scrawl-helper onboarding [--shortcut L] [--render DIR]   the welcome window (Onboarding.swift)
//   scrawl-helper settings [--pane P] [--render DIR]         the Settings window (Settings.swift)
//   scrawl-helper transcript-editor [--render PNG]          Improve Transcript: fix words, JSON in and out (TranscriptEditor.swift)
//
// Every timestamp in the output is integer milliseconds. Scrawl drives the long-running
// `mirror` command over stdin (`stop`, `cancel`) and reads its events from stdout.

import AppKit
import CoreImage
import Foundation

func renderQR(_ message: String) -> String? {
  guard let filter = CIFilter(name: "CIQRCodeGenerator") else { return nil }
  filter.setValue(Data(message.utf8), forKey: "inputMessage")
  filter.setValue("L", forKey: "inputCorrectionLevel")
  guard let image = filter.outputImage else { return nil }
  let extent = image.extent.integral
  let width = Int(extent.width)
  let height = Int(extent.height)
  guard width > 0, height > 0 else { return nil }
  var pixels = [UInt8](repeating: 255, count: width * height * 4)
  let context = CIContext(options: [.useSoftwareRenderer: true])
  context.render(
    image,
    toBitmap: &pixels,
    rowBytes: width * 4,
    bounds: extent,
    format: .RGBA8,
    colorSpace: CGColorSpaceCreateDeviceRGB()
  )
  func isDark(_ x: Int, _ y: Int) -> Bool {
    guard x >= 0, x < width, y >= 0, y < height else { return false }
    // CIImage origin is bottom-left; flip y so top row renders first.
    let flippedY = (height - 1) - y
    return pixels[(flippedY * width + x) * 4] < 128
  }
  let pad = 1
  var lines: [String] = []
  var y = -pad
  while y < height + pad {
    var line = ""
    for x in -pad ..< (width + pad) {
      let top = isDark(x, y)
      let bottom = (y + 1 < height + pad) ? isDark(x, y + 1) : false
      switch (top, bottom) {
      case (true, true): line.append("█")
      case (true, false): line.append("▀")
      case (false, true): line.append("▄")
      case (false, false): line.append(" ")
      }
    }
    lines.append(line)
    y += 2
  }
  return lines.joined(separator: "\n")
}

func emit(_ object: Any) {
  guard let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys, .withoutEscapingSlashes]) else { return }
  FileHandle.standardOutput.write(data + Data("\n".utf8))
}

func fail(_ message: String) -> Never {
  FileHandle.standardError.write(Data("scrawl-helper: \(message)\n".utf8))
  exit(1)
}

struct HelperError: LocalizedError {
  let errorDescription: String?
  init(_ message: String) { errorDescription = message }
}

func option(_ name: String, in arguments: [String]) -> String? {
  guard let index = arguments.firstIndex(of: name), index + 1 < arguments.count else { return nil }
  return arguments[index + 1]
}

/// The names in a `--vocabulary` file, one per line.
func vocabulary(_ path: String?) -> [String] {
  guard let path, let text = try? String(contentsOfFile: path, encoding: .utf8) else { return [] }
  return text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
}

/// Runs async work from a synchronous entry point, keeping the main queue free for AVFoundation.
func runAsync(_ body: @escaping () async throws -> Void) -> Never {
  Task {
    do {
      try await body()
      exit(0)
    } catch {
      fail(error.localizedDescription)
    }
  }
  dispatchMain()
}

let arguments = Array(CommandLine.arguments.dropFirst())
// Inside Scrawl Studio.app this binary is the app: started with no command (Finder, the Dock,
// `open`), it shows Studio's desk (StudioApp.swift).
if Bundle.main.bundleIdentifier == StudioApp.bundleID, arguments.first.map({ $0.hasPrefix("-") }) ?? true {
  StudioApp.run()
}
switch arguments.first {
case "devices":
  emit(Phone.cabled())
case "mirror":
  let preview = arguments.contains("--preview")
  let hidden = arguments.contains("--hidden")
  let out = option("--out", in: arguments).map { URL(filePath: $0) }
  if !preview && out == nil { fail("mirror needs --out FILE.mov or --preview") }
  Mirror.run(
    output: out, previewOnly: preview, hiddenPreview: hidden, deviceID: option("--device", in: arguments),
    microphone: option("--microphone", in: arguments).map { ($0, option("--microphone-name", in: arguments) ?? $0) },
    withoutMicrophone: arguments.contains("--no-microphone")
  )
case "bluetooth-connect":
  guard arguments.count >= 2 else { fail("bluetooth-connect needs an address (34:0E:22:4C:E5:1C)") }
  emit(Bluetooth.connect(address: arguments[1]))
case "transcribe":
  guard arguments.count >= 2 else { fail("transcribe needs a file") }
  let names = vocabulary(option("--vocabulary", in: arguments))
  runAsync { emit(try await Transcriber.transcribe(URL(filePath: arguments[1]), preferred: option("--locale", in: arguments), names: names)) }
case "transcribe-stream":
  let volatile = arguments.contains("--volatile")
  let fast = arguments.contains("--fast")
  runAsync { try await LiveTranscriber.run(preferred: option("--locale", in: arguments), volatile: volatile, fast: fast) }
case "parakeet":
  guard let model = option("--model", in: arguments) else { fail("parakeet needs FILE --model DIR or --warm --model DIR") }
  if arguments.contains("--warm") {
    do { emit(try Parakeet.warm(model: URL(filePath: model))) } catch { fail(error.localizedDescription) }
    exit(0)
  }
  guard arguments.count >= 4, !arguments[1].hasPrefix("--") else { fail("parakeet needs FILE --model DIR") }
  let names = vocabulary(option("--vocabulary", in: arguments))
  do { emit(try Parakeet.transcribe(URL(filePath: arguments[1]), model: URL(filePath: model), vocabulary: names)) } catch { fail(error.localizedDescription) }
  exit(0)
case "transcript-editor":
  TranscriptEditor.run(arguments: arguments)
case "studio":
  Studio.run(arguments: arguments)
case "studio-app":
  StudioApp.run()
case "film":
  guard arguments.count >= 2 else { fail("film needs PLAN.json") }
  runAsync { try await FilmRenderer.run(plan: URL(filePath: arguments[1])) }
case "speech-model":
  let install = arguments.contains("--install")
  runAsync { await SpeechModel.run(install: install, preferred: option("--locale", in: arguments)) }
case "frames":
  guard arguments.count >= 2, let dir = option("--out-dir", in: arguments) else {
    fail("frames needs MOVIE --out-dir DIR (--every MS | --at MS,MS…)")
  }
  let maxEdge = option("--max-edge", in: arguments).flatMap(Int.init) ?? 0
  let every = option("--every", in: arguments).flatMap(Int.init)
  let at = option("--at", in: arguments)?.split(separator: ",").compactMap { Int($0) }
  runAsync {
    emit(try await Media.frames(movie: URL(filePath: arguments[1]), outDir: URL(filePath: dir), everyMs: every, atMs: at, maxEdge: maxEdge))
  }
case "audio":
  guard arguments.count >= 3 else { fail("audio needs MOVIE OUT.wav") }
  runAsync { emit(try await Media.exportAudio(movie: URL(filePath: arguments[1]), wav: URL(filePath: arguments[2]))) }
case "shrink":
  guard arguments.count >= 2, let out = option("--out", in: arguments) else { fail("shrink needs MOVIE --out FILE.mov") }
  let maxEdge = option("--max-edge", in: arguments).flatMap(Int.init) ?? 1600
  let bitRate = option("--bitrate", in: arguments).flatMap(Int.init) ?? 2_500_000
  runAsync {
    emit(try await Media.shrink(movie: URL(filePath: arguments[1]), out: URL(filePath: out), maxEdge: maxEdge, bitRate: bitRate))
  }
case "export":
  guard arguments.count >= 2 else { fail("export needs PLAN.json") }
  runAsync { try await Exporter.run(plan: URL(filePath: arguments[1])) }
case "still":
  guard arguments.count >= 2, let out = option("--out", in: arguments) else { fail("still needs PLAN.json --at MS --out FILE.png") }
  let ms = option("--at", in: arguments).flatMap(Double.init) ?? 0
  runAsync { try await Exporter.still(plan: URL(filePath: arguments[1]), ms: ms, out: URL(filePath: out)) }
case "sound":
  guard arguments.count >= 2, let out = option("--out", in: arguments) else { fail("sound needs PLAN.json --out MIX.wav") }
  let analyze = arguments.contains("--analyze")
  runAsync { emit(try await SoundRenderer.run(plan: URL(filePath: arguments[1]), out: URL(filePath: out), analyze: analyze)) }
case "motion":
  guard arguments.count >= 2 else { fail("motion needs VIDEO") }
  runAsync { emit(try await ScreenMotion.run(video: URL(filePath: arguments[1]))) }
case "analyze-song":
  guard arguments.count >= 2 else { fail("analyze-song needs FILE") }
  runAsync { emit(try await SongAnalysis.run(URL(filePath: arguments[1]))) }
case "split-audio":
  guard arguments.count >= 2, let dir = option("--out-dir", in: arguments) else { fail("split-audio needs FILE --out-dir DIR") }
  runAsync { emit(try await SongAnalysis.split(URL(filePath: arguments[1]), outDir: URL(filePath: dir))) }
case "describe-environment":
  guard arguments.count >= 2 else { fail("describe-environment needs INPUT.json") }
  runAsync { emit(await EnvironmentPrompt.run(input: URL(filePath: arguments[1]))) }
case "probe":
  guard arguments.count >= 2 else { fail("probe needs MOVIE") }
  runAsync { emit(try await Media.probe(URL(filePath: arguments[1]))) }
case "permission-panel":
  PermissionPanel.run(arguments: arguments)
case "permissions":
  emit(Permissions.statuses())
case "sck-probe":
  let watch = option("--watch", in: arguments).flatMap(Double.init)
  runAsync { await ScreenProbe.run(watch: watch) }
case "onboarding":
  Onboarding.run(arguments: arguments)
case "playback-volume":
  runPlaybackVolume(arguments: Array(arguments.dropFirst()))
case "settings":
  SettingsWindow.run(arguments: arguments)
case "qr":
  guard arguments.count >= 2, let qr = renderQR(arguments[1]) else {
    fail("qr needs a text argument")
  }
  emit(["qr": qr])
default:
  fail("usage: scrawl-helper devices|mirror|bluetooth-connect|transcribe|transcribe-stream|parakeet|speech-model|frames|audio|probe|export|shrink|permission-panel|permissions|sck-probe|onboarding|settings|transcript-editor|qr …")
}
