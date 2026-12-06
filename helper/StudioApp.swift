// Scrawl Studio: Studio as an app of its own (`~/Applications/Scrawl Studio.app`, whose main
// executable is this helper). It opens on the desk: write what the video is, drop in anything
// (Scrawl recordings, clips, pictures, a song, notes), and Make. Scrawl's own recordings are
// listed beside it, and one made while the desk is open is offered straight away. Rust does the
// work (`scrawl film …`, src/studio/film.rs): the brief, the template's score, the shots, the
// music and the render. A recording's look opens in Studio's editor, one window each, each
// window over its own `scrawl studio BUNDLE --serve`.
//
// Scrawl hands a capture over with `open -a "Scrawl Studio" BUNDLE` (Home's Open in Studio), which
// lands here as a new film holding it.

import AVKit
import AppKit
import QuickLookThumbnailing
import SwiftUI
import UniformTypeIdentifiers

enum StudioApp {
  static let bundleID = "dev.kitlangton.scrawl.studio"

  static func run() -> Never {
    // A window's editor process can end first; writing to it must fail, not kill the app.
    signal(SIGPIPE, SIG_IGN)
    let app = NSApplication.shared
    app.setActivationPolicy(.regular)
    let delegate = MainActor.assumeIsolated { StudioAppDelegate() }
    app.delegate = delegate
    withExtendedLifetime(delegate) { app.run() }
    exit(0)
  }
}

// MARK: - The Rust side

/// The `scrawl` beside this app's executable (Scrawl Studio.app/Contents/MacOS/scrawl), else
/// beside the helper in a checkout's target folder.
enum ScrawlTool {
  static var binary: URL {
    if let path = ProcessInfo.processInfo.environment["SCRAWL_BIN"] { return URL(filePath: path) }
    let exe = URL(filePath: CommandLine.arguments[0]).resolvingSymlinksInPath()
    return exe.deletingLastPathComponent().appending(path: "scrawl")
  }

  /// Runs `scrawl args…` to the end: its exit status, stdout and stderr.
  static func run(_ args: [String]) async -> (status: Int32, out: String, err: String) {
    await Task.detached {
      let process = Process()
      process.executableURL = binary
      process.arguments = args
      let out = Pipe(), err = Pipe()
      process.standardOutput = out
      process.standardError = err
      process.standardInput = FileHandle.nullDevice
      do { try process.run() } catch { return (Int32(-1), "", error.localizedDescription) }
      let errData = Task.detached { err.fileHandleForReading.readDataToEndOfFile() }
      let outData = out.fileHandleForReading.readDataToEndOfFile()
      process.waitUntilExit()
      let e = await errData.value
      return (process.terminationStatus, String(decoding: outData, as: UTF8.self), String(decoding: e, as: UTF8.self))
    }.value
  }

  /// Runs `scrawl args…`, handing each line of its stdout to `line` on the main actor.
  static func stream(_ args: [String], line: @escaping @MainActor (String) -> Void) async -> Int32 {
    await Task.detached {
      let process = Process()
      process.executableURL = binary
      process.arguments = args
      let out = Pipe()
      process.standardOutput = out
      process.standardError = FileHandle.standardError
      process.standardInput = FileHandle.nullDevice
      do { try process.run() } catch { return Int32(-1) }
      var reader = LineReader(out.fileHandleForReading)
      while let text = reader.next() {
        await MainActor.run { line(text) }
      }
      process.waitUntilExit()
      return process.terminationStatus
    }.value
  }
}

/// Lines from a file handle, as they arrive.
struct LineReader {
  private let handle: FileHandle
  private var buffer = Data()
  init(_ handle: FileHandle) { self.handle = handle }

  mutating func next() -> String? {
    while true {
      if let nl = buffer.firstIndex(of: 0x0A) {
        let line = buffer[buffer.startIndex..<nl]
        buffer.removeSubrange(buffer.startIndex...nl)
        return String(decoding: line, as: UTF8.self)
      }
      let chunk = handle.availableData
      if chunk.isEmpty {
        guard !buffer.isEmpty else { return nil }
        defer { buffer.removeAll() }
        return String(decoding: buffer, as: UTF8.self)
      }
      buffer.append(chunk)
    }
  }
}

/// One editor window's Rust side: `scrawl studio BUNDLE --serve`, spoken to over pipes.
final class StudioHost {
  private let process = Process()
  private let input = Pipe()
  private let output = Pipe()
  private var reader: LineReader

  init(bundle: String) throws {
    process.executableURL = ScrawlTool.binary
    process.arguments = ["studio", bundle, "--serve"]
    process.standardInput = input
    process.standardOutput = output
    process.standardError = FileHandle.standardError
    reader = LineReader(output.fileHandleForReading)
    try process.run()
  }

  /// The first thing the editor says (what the window shows), read before the window opens.
  func firstLine() -> String? { reader.next() }

  func send(_ message: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: message, options: [.withoutEscapingSlashes]) else { return }
    try? input.fileHandleForWriting.write(contentsOf: data + Data("\n".utf8))
  }

  /// Every later line, on the main queue.
  func readLines(_ handle: @escaping (String) -> Void) {
    var reader = reader
    Thread.detachNewThread {
      while let line = reader.next() {
        DispatchQueue.main.async { handle(line) }
      }
    }
  }

  func close() {
    try? input.fileHandleForWriting.close()
  }
}

// MARK: - The app

@MainActor
final class StudioAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate {
  let desk = DeskModel()
  private var deskWindow: NSWindow?
  private var editors: [ObjectIdentifier: StudioWindow] = [:]
  private var launched = false
  private var waiting: [URL] = []

  func applicationWillFinishLaunching(_: Notification) {
    NSApp.mainMenu = menu()
    desk.openEditor = { [weak self] bundle in self?.openEditor(bundle) }
  }

  func applicationDidFinishLaunching(_: Notification) {
    launched = true
    showDesk()
    desk.start()
    if !waiting.isEmpty {
      desk.newFilm(with: waiting)
      waiting = []
    }
  }

  /// Files given to the app: dropped on its icon, `open -a`, Scrawl's Open in Studio.
  func application(_: NSApplication, open urls: [URL]) {
    guard launched else {
      waiting += urls
      return
    }
    showDesk()
    desk.newFilm(with: urls)
  }

  func applicationShouldHandleReopen(_: NSApplication, hasVisibleWindows _: Bool) -> Bool {
    showDesk()
    return true
  }

  func applicationShouldTerminateAfterLastWindowClosed(_: NSApplication) -> Bool { false }

  @objc func showDesk() {
    if deskWindow == nil {
      let window = NSWindow(
        contentRect: NSRect(x: 0, y: 0, width: 1180, height: 760),
        styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
        backing: .buffered,
        defer: false
      )
      window.titlebarAppearsTransparent = true
      window.titleVisibility = .hidden
      window.title = "Scrawl Studio"
      window.minSize = NSSize(width: 940, height: 600)
      window.isReleasedWhenClosed = false
      window.setFrameAutosaveName("ScrawlStudioDesk")
      let host = NSHostingView(rootView: DeskView(model: desk))
      host.safeAreaRegions = []
      window.contentView = host
      if window.frame.origin == .zero { window.center() }
      deskWindow = window
    }
    deskWindow?.makeKeyAndOrderFront(nil)
    NSApp.activate(ignoringOtherApps: true)
  }

  @objc func newFilm() {
    showDesk()
    desk.newFilm(with: [])
  }

  @objc func addFiles() {
    showDesk()
    desk.chooseFiles()
  }

  /// Studio's editor for a recording's look: its camera, frame, world and sound.
  func openEditor(_ bundle: String) {
    Task.detached {
      do {
        let host = try StudioHost(bundle: bundle)
        guard let first = host.firstLine(), !first.isEmpty else {
          await MainActor.run { self.desk.error = "Studio could not open that recording" }
          return
        }
        await MainActor.run {
          let window = StudioWindow(host: host, first: first)
          let id = ObjectIdentifier(window)
          window.onClose = { [weak self] in self?.editors[id] = nil }
          self.editors[id] = window
          window.showHosted()
        }
      } catch {
        await MainActor.run { self.desk.error = "Studio could not open that recording: \(error.localizedDescription)" }
      }
    }
  }

  private func menu() -> NSMenu {
    let main = NSMenu()
    func item(_ title: String, _ action: Selector?, _ key: String = "", _ mods: NSEvent.ModifierFlags = .command, target: AnyObject? = nil) -> NSMenuItem {
      let i = NSMenuItem(title: title, action: action, keyEquivalent: key)
      i.keyEquivalentModifierMask = mods
      i.target = target
      return i
    }
    let appMenu = NSMenu()
    appMenu.addItem(item("About Scrawl Studio", #selector(NSApplication.orderFrontStandardAboutPanel(_:))))
    appMenu.addItem(.separator())
    appMenu.addItem(item("Hide Scrawl Studio", #selector(NSApplication.hide(_:)), "h"))
    appMenu.addItem(item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]))
    appMenu.addItem(item("Show All", #selector(NSApplication.unhideAllApplications(_:))))
    appMenu.addItem(.separator())
    appMenu.addItem(item("Quit Scrawl Studio", #selector(NSApplication.terminate(_:)), "q"))
    let fileMenu = NSMenu(title: "File")
    fileMenu.addItem(item("New Film", #selector(newFilm), "n", target: self))
    fileMenu.addItem(item("Add to Film…", #selector(addFiles), "o", target: self))
    fileMenu.addItem(.separator())
    fileMenu.addItem(item("Close", #selector(NSWindow.performClose(_:)), "w"))
    let editMenu = NSMenu(title: "Edit")
    editMenu.addItem(item("Undo", Selector(("undo:")), "z"))
    editMenu.addItem(item("Redo", Selector(("redo:")), "z", [.command, .shift]))
    editMenu.addItem(.separator())
    editMenu.addItem(item("Cut", #selector(NSText.cut(_:)), "x"))
    editMenu.addItem(item("Copy", #selector(NSText.copy(_:)), "c"))
    editMenu.addItem(item("Paste", #selector(NSText.paste(_:)), "v"))
    editMenu.addItem(item("Select All", #selector(NSText.selectAll(_:)), "a"))
    let windowMenu = NSMenu(title: "Window")
    windowMenu.addItem(item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"))
    windowMenu.addItem(item("Studio Desk", #selector(showDesk), "1", target: self))
    for (title, submenu) in [("Scrawl Studio", appMenu), ("File", fileMenu), ("Edit", editMenu), ("Window", windowMenu)] {
      let top = NSMenuItem(title: title, action: nil, keyEquivalent: "")
      top.submenu = submenu
      main.addItem(top)
    }
    NSApp.windowsMenu = windowMenu
    return main
  }
}

// MARK: - What the desk shows

/// `brief.json`, as src/studio/film.rs writes it.
struct DeskBrief: Codable, Equatable {
  var words = ""
  var lengthS: Int?
  var frame = "wide"
  var loops = false
  var look = "dusk"
  var materials: [DeskMaterial] = []
  var createdMs: Int = 0
  /// The preset that directs the film; nil: Studio's own rules.
  var preset: String?
  /// A before and now's two labels, in the film's language; nil: Before and Now.
  var labels: [String]?
}

/// A preset from `scrawl film presets --json`: a guide kept where it lives, read at each Make.
struct DeskPreset: Decodable, Identifiable, Equatable {
  let name: String
  let path: String
  var builtIn = false
  var holds = ""
  var id: String { name }

  enum CodingKeys: String, CodingKey { case name, path, builtIn, holds }
  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    name = try c.decode(String.self, forKey: .name)
    path = try c.decode(String.self, forKey: .path)
    builtIn = try c.decodeIfPresent(Bool.self, forKey: .builtIn) ?? false
    holds = try c.decodeIfPresent(String.self, forKey: .holds) ?? ""
  }
}

struct DeskMaterial: Codable, Equatable, Hashable {
  var path: String
  var kind: String
  /// "before" or "now": its side of a before and now.
  var role: String?

  var footage: Bool { ["recording", "video", "picture"].contains(kind) }
}

struct DeskRecording: Decodable, Identifiable, Equatable {
  let path: String
  let createdAtMs: Int
  let title: String
  let words: String?
  let durationMs: Int
  let thumbnail: String?
  var id: String { path }
}

struct DeskFilm: Decodable, Identifiable, Equatable {
  let path: String
  let title: String
  let createdMs: Int
  let film: String?
  let materials: Int
  var id: String { path }
}

struct DeskRow: Decodable, Equatable, Hashable {
  let job: String
  let atMs: Int
  let lengthMs: Int
  let words: String
}

struct DeskResult: Equatable {
  let film: URL
  let idea: String
  let lengthMs: Int
  let notes: [String]
  let rows: [DeskRow]
  let breakMs: Int?
  let shape: String
  let made: Date
  /// The preset that directed it, and its director's notes.
  var directedBy: String? = nil
  var directorNotes: URL? = nil
}

@MainActor
final class DeskModel: ObservableObject {
  @Published var films: [DeskFilm] = []
  @Published var recordings: [DeskRecording] = []
  @Published var presets: [DeskPreset] = []
  @Published var dir: URL?
  @Published var brief = DeskBrief() {
    didSet { if brief != oldValue, !loading { scheduleSave() } }
  }
  @Published var making = false
  @Published var status = ""
  @Published var progress: Double?
  @Published var result: DeskResult?
  @Published var error: String?
  @Published var adding = false
  /// A recording Scrawl made while the desk was open, offered once.
  @Published var justRecorded: DeskRecording?
  @Published var focusWords = 0
  var openEditor: (String) -> Void = { _ in }

  private var loading = false
  private var saveTask: Task<Void, Never>?
  private var seen: Set<String>?
  private var refresher: Timer?

  static var filmsDir: URL { FileManager.default.homeDirectoryForCurrentUser.appending(path: "Movies/Scrawl Studio") }

  func start() {
    Task { await refresh() }
    // Films and presets an agent makes from a shell show up here too.
    refresher = Timer.scheduledTimer(withTimeInterval: 4, repeats: true) { [weak self] _ in
      Task { @MainActor in
        await self?.refreshRecordings()
        await self?.refreshFilms()
        await self?.refreshPresets()
      }
    }
    focusWords += 1
  }

  func refresh() async {
    await refreshRecordings()
    await refreshFilms()
    await refreshPresets()
    if dir == nil, let latest = films.first, latest.film == nil {
      // An unmade film from last time is picked up again.
      select(latest)
    }
  }

  func refreshRecordings() async {
    let run = await ScrawlTool.run(["film", "recordings", "--json", "--count", "18"])
    guard run.status == 0, let list = try? JSONDecoder().decode([DeskRecording].self, from: Data(run.out.utf8)) else { return }
    let paths = Set(list.map(\.path))
    if let seen, let fresh = list.first(where: { !seen.contains($0.path) }) {
      justRecorded = fresh
    }
    seen = paths
    if list != recordings { recordings = list }
  }

  func refreshPresets() async {
    let run = await ScrawlTool.run(["film", "presets", "--json"])
    guard run.status == 0, let list = try? JSONDecoder().decode([DeskPreset].self, from: Data(run.out.utf8)) else { return }
    if list != presets { presets = list }
  }

  var preset: DeskPreset? {
    brief.preset.flatMap { name in presets.first { $0.name.caseInsensitiveCompare(name) == .orderedSame } }
  }

  /// A file or folder becomes a preset where it lives: it is read again at every Make, so a change
  /// to it reaches the next film.
  func addPreset() {
    let panel = NSOpenPanel()
    panel.canChooseFiles = true
    panel.canChooseDirectories = true
    panel.allowsMultipleSelection = false
    panel.prompt = "Use as Preset"
    panel.message = "A guide for making films: a skill folder, a style guide, a brand book, notes. Studio keeps a reference, not a copy."
    guard panel.runModal() == .OK, let url = panel.url else { return }
    let alert = NSAlert()
    alert.messageText = "Name this preset"
    alert.informativeText = url.path
    let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 24))
    field.stringValue = url.deletingPathExtension().lastPathComponent
    alert.accessoryView = field
    alert.addButton(withTitle: "Add")
    alert.addButton(withTitle: "Cancel")
    alert.window.initialFirstResponder = field
    guard alert.runModal() == .alertFirstButtonReturn else { return }
    let name = field.stringValue.trimmingCharacters(in: .whitespaces)
    guard !name.isEmpty else { return }
    Task {
      let run = await ScrawlTool.run(["film", "preset", "add", name, url.path])
      if run.status != 0 {
        error = run.err.trimmingCharacters(in: .whitespacesAndNewlines)
        return
      }
      await refreshPresets()
      brief.preset = presets.first { $0.name.caseInsensitiveCompare(name) == .orderedSame }?.name ?? name
    }
  }

  func removePreset(_ preset: DeskPreset) {
    Task {
      _ = await ScrawlTool.run(["film", "preset", "remove", preset.name])
      if brief.preset == preset.name { brief.preset = nil }
      await refreshPresets()
    }
  }

  func refreshFilms() async {
    let run = await ScrawlTool.run(["film", "list", "--json"])
    guard run.status == 0, let list = try? JSONDecoder().decode([DeskFilm].self, from: Data(run.out.utf8)) else { return }
    if list != films { films = list }
  }

  /// A new film, holding `urls` if any.
  func newFilm(with urls: [URL]) {
    Task {
      await flushSave()
      let run = await ScrawlTool.run(["film", "new"] + urls.map(\.path))
      guard run.status == 0 else {
        error = run.err.trimmingCharacters(in: .whitespacesAndNewlines)
        return
      }
      let path = run.out.trimmingCharacters(in: .whitespacesAndNewlines)
      load(URL(filePath: path))
      result = nil
      justRecorded = nil
      focusWords += 1
      await refreshFilms()
    }
  }

  func select(_ film: DeskFilm) {
    Task {
      await flushSave()
      load(URL(filePath: film.path))
      loadResult()
    }
  }

  private func load(_ url: URL) {
    loading = true
    defer { loading = false }
    dir = url
    if let data = try? Data(contentsOf: url.appending(path: "brief.json")),
       let b = try? JSONDecoder().decode(DeskBrief.self, from: data) {
      brief = b
    } else {
      brief = DeskBrief()
    }
    error = nil
  }

  /// The last film made in this folder, if there is one.
  private func loadResult() {
    guard let dir else { return }
    let film = dir.appending(path: "film.mp4")
    guard FileManager.default.fileExists(atPath: film.path) else {
      result = nil
      return
    }
    let made = (try? FileManager.default.attributesOfItem(atPath: film.path)[.modificationDate] as? Date) ?? Date()
    let summary = (try? Data(contentsOf: dir.appending(path: "film-summary.json"))).flatMap { try? JSONDecoder().decode(FilmSummary.self, from: $0) }
    result = DeskResult(
      film: film, idea: summary?.idea ?? "", lengthMs: summary?.lengthMs ?? 0, notes: summary?.notes ?? [],
      rows: summary?.rows ?? [], breakMs: summary?.breakMs, shape: summary?.shape ?? "", made: made,
      directedBy: summary?.directedBy?.preset, directorNotes: summary?.directedBy?.notes.map { URL(filePath: $0) }
    )
  }

  private func ensureFilm() async -> URL? {
    if let dir { return dir }
    let run = await ScrawlTool.run(["film", "new"])
    guard run.status == 0 else {
      error = run.err.trimmingCharacters(in: .whitespacesAndNewlines)
      return nil
    }
    let url = URL(filePath: run.out.trimmingCharacters(in: .whitespacesAndNewlines))
    let words = brief
    load(url)
    // Anything typed before the folder existed is kept.
    loading = true
    brief.words = words.words
    brief.frame = words.frame
    brief.lengthS = words.lengthS
    brief.loops = words.loops
    brief.look = words.look
    loading = false
    await flushSave(force: true)
    await refreshFilms()
    return url
  }

  private func scheduleSave() {
    saveTask?.cancel()
    saveTask = Task {
      try? await Task.sleep(for: .milliseconds(400))
      guard !Task.isCancelled else { return }
      await flushSave(force: true)
    }
  }

  func flushSave(force: Bool = false) async {
    if !force, saveTask == nil { return }
    saveTask?.cancel()
    saveTask = nil
    var target = dir
    if target == nil {
      // Nothing written or dropped yet: no folder for it.
      if brief.words.isEmpty && brief.materials.isEmpty { return }
      target = await ensureFilm()
    }
    guard let target else { return }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .withoutEscapingSlashes]
    guard let data = try? encoder.encode(brief) else { return }
    try? data.write(to: target.appending(path: "brief.json"), options: .atomic)
  }

  func add(_ urls: [URL]) {
    guard !urls.isEmpty else { return }
    adding = true
    Task {
      defer { adding = false }
      guard let dir = await ensureFilm() else { return }
      await flushSave(force: true)
      let run = await ScrawlTool.run(["film", "add", dir.path] + urls.map(\.path))
      if run.status != 0 { error = run.err.trimmingCharacters(in: .whitespacesAndNewlines) }
      let skipped = run.out.split(separator: "\n").filter { $0.hasPrefix("Left out") }
      if !skipped.isEmpty { error = skipped.joined(separator: "\n") }
      load(dir)
      await refreshFilms()
    }
  }

  func addText(_ text: String) {
    let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !t.isEmpty else { return }
    brief.words = brief.words.isEmpty ? t : brief.words + "\n" + t
  }

  func remove(_ material: DeskMaterial) {
    brief.materials.removeAll { $0 == material }
  }

  /// Makes `material` the before or the now (nil: neither); one of each, so the side it takes
  /// leaves whatever had it.
  func setRole(_ material: DeskMaterial, _ role: String?) {
    for i in brief.materials.indices {
      if brief.materials[i] == material {
        brief.materials[i].role = role
      } else if role != nil, brief.materials[i].role == role {
        brief.materials[i].role = nil
      }
    }
  }

  /// Whether the film is a before and now: one footage given each side.
  var compares: Bool {
    brief.materials.contains { $0.role == "before" } && brief.materials.contains { $0.role == "now" }
  }

  func chooseFiles() {
    let panel = NSOpenPanel()
    panel.allowsMultipleSelection = true
    panel.canChooseDirectories = true
    panel.canChooseFiles = true
    panel.prompt = "Add"
    panel.message = "Recordings, clips, pictures, a song or notes"
    if panel.runModal() == .OK { add(panel.urls) }
  }

  func make() {
    guard !making else { return }
    making = true
    status = "Starting"
    progress = nil
    error = nil
    Task {
      defer {
        making = false
        progress = nil
      }
      guard let dir = await ensureFilm() else { return }
      await flushSave(force: true)
      var failed: String?
      let status = await ScrawlTool.stream(["film", "make", dir.path, "--json"]) { [weak self] line in
        guard let self, let data = line.data(using: .utf8),
              let value = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { return }
        if let say = value["say"] as? String {
          self.status = say
        } else if let p = value["progress"] as? Double {
          self.progress = p
        } else if let e = value["error"] as? String {
          failed = e
        } else if let done = value["done"] as? [String: Any],
                  let json = try? JSONSerialization.data(withJSONObject: done),
                  let summary = try? JSONDecoder().decode(FilmSummary.self, from: json) {
          try? json.write(to: dir.appending(path: "film-summary.json"), options: .atomic)
          self.result = DeskResult(
            film: URL(filePath: summary.film), idea: summary.idea, lengthMs: summary.lengthMs, notes: summary.notes,
            rows: summary.rows, breakMs: summary.breakMs, shape: summary.shape, made: Date(),
            directedBy: summary.directedBy?.preset, directorNotes: summary.directedBy?.notes.map { URL(filePath: $0) }
          )
        }
      }
      if status != 0 || failed != nil { error = failed ?? "The film could not be made" }
      await refreshFilms()
    }
  }

  func addJustRecorded() {
    guard let r = justRecorded else { return }
    justRecorded = nil
    add([URL(filePath: r.path)])
  }
}

/// What `scrawl film make --json` says when it's done.
struct FilmSummary: Decodable {
  let film: String
  let idea: String
  let lengthMs: Int
  let notes: [String]
  var rows: [DeskRow] = []
  var breakMs: Int?
  var shape: String = ""
  var directedBy: Directed?

  struct Directed: Decodable {
    let preset: String
    let notes: String?
  }

  enum CodingKeys: String, CodingKey { case film, idea, lengthMs, notes, rows, breakMs, shape, directedBy }
  init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    film = try c.decode(String.self, forKey: .film)
    idea = try c.decodeIfPresent(String.self, forKey: .idea) ?? ""
    lengthMs = try c.decodeIfPresent(Int.self, forKey: .lengthMs) ?? 0
    notes = try c.decodeIfPresent([String].self, forKey: .notes) ?? []
    rows = try c.decodeIfPresent([DeskRow].self, forKey: .rows) ?? []
    breakMs = try c.decodeIfPresent(Int.self, forKey: .breakMs)
    shape = try c.decodeIfPresent(String.self, forKey: .shape) ?? ""
    directedBy = try c.decodeIfPresent(Directed.self, forKey: .directedBy)
  }
}

// MARK: - The desk

struct DeskView: View {
  @ObservedObject var model: DeskModel
  @State private var dropping = false

  var body: some View {
    HStack(spacing: 0) {
      DeskSidebar(model: model)
        .frame(width: 250)
      Divider()
      HStack(alignment: .top, spacing: 0) {
        DeskBriefView(model: model, dropping: $dropping)
          .frame(minWidth: 380, idealWidth: 440, maxWidth: 520)
        Divider()
        DeskResultView(model: model)
          .frame(maxWidth: .infinity, maxHeight: .infinity)
      }
    }
    .background(Color(nsColor: .windowBackgroundColor))
    .onDrop(of: [.fileURL, .plainText], isTargeted: $dropping) { providers in
      receive(providers)
      return true
    }
  }

  private func receive(_ providers: [NSItemProvider]) {
    for provider in providers {
      if provider.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
        _ = provider.loadObject(ofClass: URL.self) { url, _ in
          guard let url else { return }
          Task { @MainActor in model.add([url]) }
        }
      } else if provider.canLoadObject(ofClass: String.self) {
        _ = provider.loadObject(ofClass: String.self) { text, _ in
          guard let text else { return }
          Task { @MainActor in model.addText(text) }
        }
      }
    }
  }
}

struct DeskSidebar: View {
  @ObservedObject var model: DeskModel

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      Button {
        model.newFilm(with: [])
      } label: {
        Label("New film", systemImage: "plus")
          .frame(maxWidth: .infinity, alignment: .leading)
      }
      .buttonStyle(.borderless)
      .font(.system(size: 13, weight: .semibold))
      .padding(.horizontal, 14)
      .padding(.top, 44)
      .padding(.bottom, 10)

      ScrollView {
        VStack(alignment: .leading, spacing: 2) {
          section("Films")
          if model.films.isEmpty {
            Text("Films you make are kept in Movies › Scrawl Studio.")
              .font(.system(size: 11)).foregroundStyle(.secondary)
              .padding(.horizontal, 14).padding(.bottom, 8)
          }
          ForEach(model.films) { film in
            Button { model.select(film) } label: {
              HStack(spacing: 8) {
                Image(systemName: film.film == nil ? "doc.text" : "film")
                  .foregroundStyle(.secondary)
                  .frame(width: 16)
                VStack(alignment: .leading, spacing: 1) {
                  Text(film.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
                  Text(Self.when(film.createdMs)).font(.system(size: 10)).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
              }
              .padding(.horizontal, 10).padding(.vertical, 5)
              .background(RoundedRectangle(cornerRadius: 6).fill(model.dir?.path == film.path ? Color.studio.opacity(0.16) : .clear))
              .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .padding(.horizontal, 4)
          }
          section("From Scrawl")
          if model.recordings.isEmpty {
            Text("Record with Scrawl's shortcut; recordings land here.")
              .font(.system(size: 11)).foregroundStyle(.secondary)
              .padding(.horizontal, 14)
          }
          ForEach(model.recordings) { r in
            DeskRecordingRow(recording: r, add: { model.add([URL(filePath: r.path)]) }, edit: { model.openEditor(r.path) })
              .padding(.horizontal, 4)
          }
        }
        .padding(.bottom, 12)
      }
    }
    .background(.thinMaterial)
  }

  private func section(_ title: String) -> some View {
    Text(title.uppercased())
      .font(.system(size: 10, weight: .semibold))
      .foregroundStyle(.secondary)
      .padding(.horizontal, 14)
      .padding(.top, 14)
      .padding(.bottom, 4)
  }

  static func when(_ ms: Int) -> String {
    let date = Date(timeIntervalSince1970: Double(ms) / 1000)
    return date.formatted(.relative(presentation: .named))
  }
}

struct DeskRecordingRow: View {
  let recording: DeskRecording
  let add: () -> Void
  let edit: () -> Void
  @State private var hovering = false

  var body: some View {
    HStack(spacing: 8) {
      DeskThumb(path: recording.thumbnail, size: CGSize(width: 46, height: 30))
      VStack(alignment: .leading, spacing: 1) {
        // What was said tells captures of one window apart; the window's name goes under it.
        Text(recording.words.map { "“\($0)”" } ?? recording.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
        Text([recording.words == nil ? nil : recording.title, clockText(recording.durationMs), DeskSidebar.when(recording.createdAtMs)].compactMap { $0 }.joined(separator: " · "))
          .font(.system(size: 10)).foregroundStyle(.secondary).lineLimit(1)
      }
      Spacer(minLength: 0)
      if hovering {
        Button(action: edit) { Image(systemName: "slider.horizontal.3") }
          .buttonStyle(.borderless).help("Its look in Studio's editor: camera, frame, world, sound")
        Button(action: add) { Image(systemName: "plus.circle.fill") }
          .buttonStyle(.borderless).help("Add to this film")
      }
    }
    .padding(.horizontal, 10).padding(.vertical, 4)
    .background(RoundedRectangle(cornerRadius: 6).fill(hovering ? Color.primary.opacity(0.06) : .clear))
    .contentShape(Rectangle())
    .onHover { hovering = $0 }
    .onTapGesture(count: 2, perform: add)
    .contextMenu {
      Button("Add to This Film", action: add)
      Button("Open in Studio's Editor", action: edit)
      Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: recording.path)]) }
    }
    .onDrag { NSItemProvider(object: URL(filePath: recording.path) as NSURL) }
  }
}

func clockText(_ ms: Int) -> String {
  let s = ms / 1000
  return "\(s / 60):\(String(format: "%02d", s % 60))"
}

/// A file's thumbnail: a recording's contact sheet, a picture, a clip's frame, a song's icon.
struct DeskThumb: View {
  let path: String?
  let size: CGSize
  @State private var image: NSImage?

  var body: some View {
    ZStack {
      RoundedRectangle(cornerRadius: 5).fill(Color.primary.opacity(0.08))
      if let image {
        Image(nsImage: image).resizable().aspectRatio(contentMode: .fill)
      }
    }
    .frame(width: size.width, height: size.height)
    .clipShape(RoundedRectangle(cornerRadius: 5))
    .task(id: path) { image = await Self.load(path, size: size) }
  }

  static func load(_ path: String?, size: CGSize) async -> NSImage? {
    guard let path else { return nil }
    var url = URL(filePath: path)
    if url.pathExtension == "scrawl" {
      let sheet = url.appending(path: "contact-sheet.png")
      if FileManager.default.fileExists(atPath: sheet.path) { url = sheet }
    }
    let request = QLThumbnailGenerator.Request(
      fileAt: url, size: CGSize(width: size.width * 2, height: size.height * 2), scale: 2, representationTypes: .all
    )
    return try? await QLThumbnailGenerator.shared.generateBestRepresentation(for: request).nsImage
  }
}

struct DeskBriefView: View {
  @ObservedObject var model: DeskModel
  @Binding var dropping: Bool
  @FocusState private var wordsFocused: Bool

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 18) {
        Text("Make a video")
          .font(.system(size: 22, weight: .bold))
          .padding(.top, 40)

        if let fresh = model.justRecorded {
          HStack(spacing: 10) {
            DeskThumb(path: fresh.thumbnail, size: CGSize(width: 46, height: 30))
            VStack(alignment: .leading, spacing: 1) {
              Text("Just recorded with Scrawl").font(.system(size: 11)).foregroundStyle(.secondary)
              Text(fresh.title).font(.system(size: 12, weight: .semibold)).lineLimit(1)
            }
            Spacer()
            Button("Add") { model.addJustRecorded() }.buttonStyle(.borderedProminent).controlSize(.small)
            Button { model.justRecorded = nil } label: { Image(systemName: "xmark") }.buttonStyle(.borderless)
          }
          .padding(10)
          .background(RoundedRectangle(cornerRadius: 10).fill(Color.studio.opacity(0.12)))
        }

        VStack(alignment: .leading, spacing: 6) {
          ZStack(alignment: .topLeading) {
            if model.brief.words.isEmpty {
              Text(model.brief.preset == nil
                ? "What is it? One sentence is the idea.\nLines after it go on screen.\nEnd with what to do, and a name."
                : "Tell the director what you want: the idea, who it's for,\nwhat to show, how long, how it ends. Say it any way.")
                .font(.system(size: 14))
                .foregroundStyle(.tertiary)
                .padding(.horizontal, 5)
                .padding(.vertical, 8)
                .allowsHitTesting(false)
            }
            TextEditor(text: $model.brief.words)
              .font(.system(size: 14))
              .scrollContentBackground(.hidden)
              .focused($wordsFocused)
              .frame(minHeight: 120, maxHeight: 220)
          }
          .padding(6)
          .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.05)))
          Text(model.brief.preset == nil
            ? "A line starting music: or look: sets the sound or the world, and isn't shown."
            : "Your words are the director's brief; the preset is how it makes films.")
            .font(.system(size: 11)).foregroundStyle(.secondary)
        }

        DeskMaterials(model: model, dropping: dropping)

        DeskOptions(model: model)

        DeskMakeButton(model: model)

        if let error = model.error {
          Text(error)
            .font(.system(size: 12))
            .foregroundStyle(.red)
            .textSelection(.enabled)
        }
        Spacer(minLength: 20)
      }
      .padding(.horizontal, 24)
    }
    .onChange(of: model.focusWords) { _, _ in
      DispatchQueue.main.async { wordsFocused = true }
    }
    .onAppear { wordsFocused = true }
  }
}

struct DeskMaterials: View {
  @ObservedObject var model: DeskModel
  let dropping: Bool

  private let columns = [GridItem(.adaptive(minimum: 96, maximum: 120), spacing: 10)]

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      if !model.brief.materials.isEmpty {
        LazyVGrid(columns: columns, alignment: .leading, spacing: 10) {
          ForEach(model.brief.materials, id: \.self) { m in
            DeskMaterialTile(material: m, title: model.recordings.first { $0.path == m.path }.map { $0.words.map { "“\($0)”" } ?? $0.title }, dir: model.dir, remove: { model.remove(m) }, edit: m.kind == "recording" ? { model.openEditor(m.path) } : nil, setRole: { model.setRole(m, $0) })
          }
        }
      }
      Button { model.chooseFiles() } label: {
        HStack(spacing: 10) {
          if model.adding {
            ProgressView().controlSize(.small)
            Text("Adding…")
          } else {
            Image(systemName: "square.and.arrow.down.on.square")
              .font(.system(size: 18))
            VStack(alignment: .leading, spacing: 2) {
              Text("Drop anything here").font(.system(size: 13, weight: .semibold))
              Text("Recordings, clips, pictures, a song, notes").font(.system(size: 11)).foregroundStyle(.secondary)
            }
          }
          Spacer()
        }
        .padding(14)
        .frame(maxWidth: .infinity)
        .background(
          RoundedRectangle(cornerRadius: 10)
            .strokeBorder(style: StrokeStyle(lineWidth: 1.5, dash: [5, 4]))
            .foregroundStyle(dropping ? Color.studio : Color.primary.opacity(0.25))
        )
        .background(RoundedRectangle(cornerRadius: 10).fill(dropping ? Color.studio.opacity(0.08) : .clear))
        .contentShape(Rectangle())
      }
      .buttonStyle(.plain)
    }
  }
}

struct DeskMaterialTile: View {
  let material: DeskMaterial
  /// A recording's name from Scrawl's list, when it is there.
  var title: String? = nil
  let dir: URL?
  let remove: () -> Void
  let edit: (() -> Void)?
  /// Makes it the before ("before"), the now ("now") or neither (nil).
  var setRole: ((String?) -> Void)? = nil
  @State private var hovering = false

  private var path: String {
    material.path.hasPrefix("/") ? material.path : (dir?.appending(path: material.path).path ?? material.path)
  }

  private var icon: String {
    switch material.kind {
    case "recording": "record.circle"
    case "video": "film"
    case "picture": "photo"
    case "song": "music.note"
    default: "doc.text"
    }
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      ZStack(alignment: .topTrailing) {
        DeskThumb(path: path, size: CGSize(width: 104, height: 64))
          .overlay(alignment: .bottomLeading) {
            // Its side of a before and now, drawn as the film draws it: the now light.
            if let role = material.role {
              Text(role == "now" ? "Now" : "Before")
                .font(.system(size: 9, weight: .semibold))
                .padding(.horizontal, 6).padding(.vertical, 2)
                .foregroundStyle(role == "now" ? Color.black : Color.white)
                .background(Capsule().fill(role == "now" ? Color.white : Color.black.opacity(0.65)))
                .padding(4)
            }
          }
        if hovering {
          Button(action: remove) {
            Image(systemName: "xmark.circle.fill").font(.system(size: 15)).foregroundStyle(.white, .black.opacity(0.6))
          }
          .buttonStyle(.plain).padding(4).help("Take it out of the film")
        }
      }
      HStack(spacing: 4) {
        Image(systemName: icon).font(.system(size: 9)).foregroundStyle(.secondary)
        Text(title ?? URL(filePath: material.path).deletingPathExtension().lastPathComponent)
          .font(.system(size: 10)).lineLimit(1).truncationMode(.middle)
        if let edit, hovering {
          Spacer(minLength: 0)
          Button(action: edit) { Image(systemName: "slider.horizontal.3").font(.system(size: 10)) }
            .buttonStyle(.borderless).help("Its look in Studio's editor")
        }
      }
      .frame(width: 104, alignment: .leading)
    }
    .contentShape(Rectangle())
    .onHover { hovering = $0 }
    .onTapGesture(count: 2) { edit?() }
    .contextMenu {
      if let edit { Button("Open in Studio's Editor", action: edit) }
      Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)]) }
      if let setRole, material.footage {
        Divider()
        Button("Use as the Before") { setRole("before") }.disabled(material.role == "before")
        Button("Use as the Now") { setRole("now") }.disabled(material.role == "now")
        if material.role != nil { Button("Neither Before nor Now") { setRole(nil) } }
      }
      Divider()
      Button("Take Out of the Film", action: remove)
    }
    .accessibilityElement(children: .combine)
    .accessibilityAction(named: "Open in Studio's Editor") { edit?() }
    .accessibilityAction(named: "Take Out of the Film", remove)
    .accessibilityAction(named: "Use as the Before") { setRole?("before") }
    .accessibilityAction(named: "Use as the Now") { setRole?("now") }
  }
}

struct DeskOptions: View {
  @ObservedObject var model: DeskModel
  private let looks: [(String, [Color])] = [
    ("dusk", [Color(red: 0x2b / 255, green: 0x1b / 255, blue: 0x5a / 255), Color(red: 0xe0 / 255, green: 0x70 / 255, blue: 0x5c / 255)]),
    ("ocean", [Color(red: 0x0f / 255, green: 0x2f / 255, blue: 0x57 / 255), Color(red: 0x2b / 255, green: 0xa6 / 255, blue: 0xa1 / 255)]),
    ("mint", [Color(red: 0xbf / 255, green: 0xee / 255, blue: 0xdd / 255), Color(red: 0x5f / 255, green: 0xb6 / 255, blue: 0xd2 / 255)]),
    ("graphite", [Color(red: 0x1c / 255, green: 0x1d / 255, blue: 0x21 / 255), Color(red: 0x45 / 255, green: 0x48 / 255, blue: 0x4f / 255)]),
    ("paper", [Color(red: 0.96, green: 0.95, blue: 0.92), Color(red: 0.86, green: 0.84, blue: 0.79)]),
  ]

  /// One of a before and now's two labels, in the film's language.
  private func label(_ n: Int) -> Binding<String> {
    Binding(
      get: { model.brief.labels?[safe: n] ?? ["Before", "Now"][n] },
      set: { text in
        var labels = model.brief.labels ?? ["Before", "Now"]
        while labels.count < 2 { labels.append(["Before", "Now"][labels.count]) }
        labels[n] = text
        model.brief.labels = labels == ["Before", "Now"] ? nil : labels
      }
    )
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 12) {
      if model.compares {
        HStack(spacing: 12) {
          Text("Labels").font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
          TextField("Before", text: label(0)).textFieldStyle(.roundedBorder).frame(width: 110)
          TextField("Now", text: label(1)).textFieldStyle(.roundedBorder).frame(width: 110)
          Text("in the film's language").font(.system(size: 11)).foregroundStyle(.tertiary)
        }
      }
      HStack(spacing: 12) {
        Text("Frame").font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
        Picker("", selection: $model.brief.frame) {
          Text("Wide").tag("wide")
          Text("Tall").tag("tall")
          Text("Square").tag("square")
        }
        .pickerStyle(.segmented).labelsHidden().frame(width: 220)
      }
      HStack(spacing: 12) {
        Text("Length").font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
        Picker("", selection: $model.brief.lengthS) {
          Text("As needed").tag(Int?.none)
          Text("6 s").tag(Int?.some(6))
          Text("15 s").tag(Int?.some(15))
          Text("30 s").tag(Int?.some(30))
          Text("60 s").tag(Int?.some(60))
        }
        .pickerStyle(.segmented).labelsHidden().frame(width: 300)
      }
      HStack(spacing: 12) {
        Text("Look").font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
        ForEach(looks, id: \.0) { look in
          Button { model.brief.look = look.0 } label: {
            Circle()
              .fill(LinearGradient(colors: look.1, startPoint: .topLeading, endPoint: .bottomTrailing))
              .frame(width: 22, height: 22)
              .overlay(Circle().strokeBorder(model.brief.look == look.0 ? Color.studio : Color.primary.opacity(0.15), lineWidth: model.brief.look == look.0 ? 2.5 : 1))
          }
          .buttonStyle(.plain)
          .help(look.0.capitalized)
        }
        Spacer()
        Toggle("Loop", isOn: $model.brief.loops)
          .toggleStyle(.switch).controlSize(.small)
          .help("The end leads back into the start, with no closing cards")
      }
      HStack(alignment: .top, spacing: 12) {
        Text("Preset").font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
          .padding(.top, 4)
        VStack(alignment: .leading, spacing: 4) {
          HStack(spacing: 8) {
            Picker("", selection: $model.brief.preset) {
              Text("Studio's rules").tag(String?.none)
              ForEach(model.presets) { p in
                Text(p.name).tag(Optional(p.name))
              }
            }
            .labelsHidden().pickerStyle(.menu).frame(width: 210)
            Button { model.addPreset() } label: { Image(systemName: "plus") }
              .buttonStyle(.borderless)
              .help("Add a preset: a file or folder of guidance, kept where it is and read at every Make")
            if let p = model.preset {
              Button { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: p.path)]) } label: { Image(systemName: "folder") }
                .buttonStyle(.borderless).help("Show the preset in Finder")
              if !p.builtIn {
                Button { model.removePreset(p) } label: { Image(systemName: "minus") }
                  .buttonStyle(.borderless).help("Take it off the list; its files stay")
              }
            }
          }
          Text(presetLine).font(.system(size: 11)).foregroundStyle(.secondary).lineLimit(2)
            .fixedSize(horizontal: false, vertical: true)
        }
      }
    }
  }

  private var presetLine: String {
    guard let name = model.brief.preset else {
      return "Studio's own rules: the template's numbers, fast, no agent."
    }
    guard let p = model.preset else { return "\(name) isn't in your presets any more." }
    if p.holds.isEmpty { return "Its files are gone from \(p.path)." }
    return "Claude Code directs, following \(p.holds), read fresh at every Make."
  }
}

struct DeskMakeButton: View {
  @ObservedObject var model: DeskModel

  var body: some View {
    Button { model.make() } label: {
      HStack(spacing: 10) {
        if model.making {
          if let p = model.progress {
            ProgressView(value: p).progressViewStyle(.circular).controlSize(.small).tint(.white)
            Text("Rendering \(Int(p * 100))%")
          } else {
            ProgressView().controlSize(.small).tint(.white)
            Text(model.status).lineLimit(1)
          }
        } else {
          Image(systemName: "sparkles")
          Text(model.result == nil ? "Make the video" : "Make it again")
        }
      }
      .font(.system(size: 14, weight: .semibold))
      .foregroundStyle(.white)
      .frame(maxWidth: .infinity)
      .padding(.vertical, 12)
      .background(RoundedRectangle(cornerRadius: 10).fill(Color.studio.opacity(model.making ? 0.75 : 1)))
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .disabled(model.making)
    .keyboardShortcut(.return, modifiers: .command)
    .animation(.easeOut(duration: 0.15), value: model.making)
  }
}

struct DeskResultView: View {
  @ObservedObject var model: DeskModel

  var body: some View {
    if let result = model.result {
      ScrollView {
        VStack(alignment: .leading, spacing: 14) {
          DeskPlayer(url: result.film, stamp: result.made)
            .aspectRatio(aspect, contentMode: .fit)
            .frame(maxWidth: .infinity, maxHeight: 460)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .padding(.top, 40)
          if !result.rows.isEmpty {
            DeskBeatStrip(rows: result.rows, length: result.lengthMs, breakMs: result.breakMs)
          }
          if !result.idea.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
              Text("THE IDEA").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
              Text(result.idea).font(.system(size: 14, weight: .medium))
              Text("\(result.shape) · \(String(format: "%.1f", Double(result.lengthMs) / 1000)) s · \(result.directedBy.map { "directed by \($0)" } ?? "every cut on the beat")")
                .font(.system(size: 11)).foregroundStyle(.secondary)
            }
          }
          HStack(spacing: 10) {
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([result.film]) }
            Button("Open the score") {
              NSWorkspace.shared.open(result.film.deletingLastPathComponent().appending(path: "score.md"))
            }
            .help("The video template's hand-over: the idea, the shape, every beat and how long it is, and the timing pass that is yours")
            if let notes = result.directorNotes {
              Button("Director's notes") { NSWorkspace.shared.open(notes) }
                .help("What \(result.directedBy ?? "the director") changed from Studio's draft, and why")
            }
          }
          .controlSize(.regular)
          if !result.notes.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
              ForEach(result.notes, id: \.self) { note in
                Text("• \(note)").font(.system(size: 11)).foregroundStyle(.secondary)
              }
            }
          }
        }
        .padding(.horizontal, 24)
        .padding(.bottom, 24)
      }
    } else {
      VStack(alignment: .leading, spacing: 16) {
        Spacer()
        Text("Your film appears here").font(.system(size: 17, weight: .semibold))
        VStack(alignment: .leading, spacing: 10) {
          step("1", "The idea", "Your first sentence. Studio builds the film around it.")
          step("2", "The shape", "A steady stretch, one break where everything changes, and a landing.")
          step("3", "The score", "Every beat timed for reading and seeing, every cut on the music's beat.")
          step("4", "The film", "Recordings in their Studio look, music written for it, rendered to an .mp4.")
        }
        Spacer()
      }
      .padding(32)
      .frame(maxWidth: 460)
    }
  }

  private var aspect: CGFloat {
    switch model.brief.frame {
    case "tall": 9.0 / 16.0
    case "square": 1
    default: 16.0 / 9.0
    }
  }

  private func step(_ n: String, _ title: String, _ detail: String) -> some View {
    HStack(alignment: .top, spacing: 10) {
      Text(n).font(.system(size: 12, weight: .bold)).foregroundStyle(.secondary)
        .frame(width: 20, height: 20).background(Circle().fill(Color.primary.opacity(0.07)))
      VStack(alignment: .leading, spacing: 2) {
        Text(title).font(.system(size: 13, weight: .semibold))
        Text(detail).font(.system(size: 12)).foregroundStyle(.secondary)
      }
    }
  }
}

/// The film's beats as a strip: each its length, coloured by its job, the break marked.
struct DeskBeatStrip: View {
  let rows: [DeskRow]
  let length: Int
  let breakMs: Int?

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      GeometryReader { geo in
        let total = CGFloat(max(1, length))
        ZStack(alignment: .topLeading) {
          ForEach(rows, id: \.self) { row in
            let x = CGFloat(row.atMs) / total * geo.size.width
            let w = max(2, CGFloat(row.lengthMs) / total * geo.size.width - 1.5)
            let h = height(row.job) * geo.size.height
            RoundedRectangle(cornerRadius: 2.5)
              .fill(color(row.job))
              .frame(width: w, height: h)
              .offset(x: x, y: geo.size.height - h)
              .help("\(row.job) · \(String(format: "%.1f", Double(row.lengthMs) / 1000)) s\(row.words.isEmpty ? "" : " · \(row.words)")")
          }
        }
      }
      .frame(height: 44)
      HStack {
        Text("calm, steady").font(.system(size: 10)).foregroundStyle(.secondary)
        Spacer()
        if let b = breakMs {
          Text("the break at \(String(format: "%.1f", Double(b) / 1000)) s").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
        }
        Spacer()
        Text("\(String(format: "%.1f", Double(length) / 1000)) s").font(.system(size: 10)).foregroundStyle(.secondary)
      }
    }
  }

  private func height(_ job: String) -> CGFloat {
    switch job {
    case "break", "reveal": 1
    case "build", "landing": 0.62
    case "wait": 0.45
    case "hook": 0.4
    default: 0.32
    }
  }

  private func color(_ job: String) -> Color {
    switch job {
    case "break", "reveal": Color.studio
    case "build", "wait": Color.studio.opacity(0.55)
    case "landing": Color.studio.opacity(0.4)
    default: .primary.opacity(0.22)
    }
  }
}

/// The film, playing on a loop, quiet until the person turns it up.
struct DeskPlayer: NSViewRepresentable {
  let url: URL
  let stamp: Date

  final class Coordinator {
    var looper: AVPlayerLooper?
    var key: String = ""
  }

  func makeCoordinator() -> Coordinator { Coordinator() }

  func makeNSView(context: Context) -> AVPlayerView {
    let view = AVPlayerView()
    view.controlsStyle = .floating
    view.showsFullScreenToggleButton = true
    return view
  }

  func updateNSView(_ view: AVPlayerView, context: Context) {
    let key = "\(url.path)@\(stamp.timeIntervalSince1970)"
    guard context.coordinator.key != key else { return }
    context.coordinator.key = key
    let item = AVPlayerItem(asset: AVURLAsset(url: url))
    let player = AVQueuePlayer()
    player.isMuted = true
    context.coordinator.looper = AVPlayerLooper(player: player, templateItem: item)
    view.player = player
    player.play()
  }
}

extension Color {
  /// Studio's own colour, the violet of its icon: the system accent can be graphite, and then the
  /// Make button looks switched off.
  static let studio = Color(red: 0.56, green: 0.42, blue: 0.98)
}

extension Array {
  subscript(safe index: Int) -> Element? { indices.contains(index) ? self[index] : nil }
}
