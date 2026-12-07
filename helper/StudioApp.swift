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
    // `SCRAWL_DESK_RENDER=FILE.png` draws the desk to a picture and quits, never shown, for
    // checking its layout (with `SCRAWL_FILMS_DIR` and `SCRAWL_DESK_FILM` naming the film shown).
    app.setActivationPolicy(StudioAppDelegate.renderTo == nil ? .regular : .accessory)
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

  /// Whether the `scrawl` this app runs is there.
  static var present: Bool { FileManager.default.isExecutableFile(atPath: binary.path) }

  /// Runs `scrawl args…`, handing each line of its stdout to `line` on the main actor; `started`
  /// gets its process id, for stopping it.
  static func stream(_ args: [String], started: @escaping @MainActor (Int32) -> Void = { _ in },
                     line: @escaping @MainActor (String) -> Void) async -> Int32 {
    await Task.detached {
      let process = Process()
      process.executableURL = binary
      process.arguments = args
      let out = Pipe()
      process.standardOutput = out
      process.standardError = FileHandle.standardError
      process.standardInput = FileHandle.nullDevice
      do { try process.run() } catch { return Int32(-1) }
      let pid = process.processIdentifier
      await MainActor.run { started(pid) }
      var reader = LineReader(out.fileHandleForReading)
      while let text = reader.next() {
        await MainActor.run { line(text) }
      }
      process.waitUntilExit()
      return process.terminationStatus
    }.value
  }
}

/// Stops `pid` and everything it started (a director's `claude`, its `ffmpeg`), children first
/// found, then all at once, so none is left running on its own.
func stopTree(_ pid: Int32) {
  var all: [Int32] = []
  var queue = [pid]
  while let next = queue.popLast() {
    all.append(next)
    let p = Process()
    p.executableURL = URL(filePath: "/usr/bin/pgrep")
    p.arguments = ["-P", String(next)]
    let out = Pipe()
    p.standardOutput = out
    p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { continue }
    let data = out.fileHandleForReading.readDataToEndOfFile()
    p.waitUntilExit()
    queue += String(decoding: data, as: UTF8.self).split(separator: "\n").compactMap { Int32($0) }
  }
  for p in all { kill(p, SIGTERM) }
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

  /// Every later line, on the main queue; `ended` once it stops talking, unless closed by us.
  func readLines(_ handle: @escaping (String) -> Void, ended: @escaping () -> Void = {}) {
    var reader = reader
    Thread.detachNewThread { [weak self] in
      while let line = reader.next() {
        DispatchQueue.main.async { handle(line) }
      }
      DispatchQueue.main.async {
        guard let self, !self.closed else { return }
        ended()
      }
    }
  }

  private(set) var closed = false

  func close() {
    closed = true
    try? input.fileHandleForWriting.close()
  }
}

// MARK: - The app

@MainActor
final class StudioAppDelegate: NSObject, NSApplicationDelegate, NSWindowDelegate, NSMenuItemValidation {
  let desk = DeskModel()
  private var deskWindow: NSWindow?
  /// The editor windows, by the recording each shows: one window a recording, so two never write
  /// to one recording's settings.
  private var editors: [String: StudioWindow] = [:]
  private var launched = false
  private var waiting: [URL] = []

  func applicationWillFinishLaunching(_: Notification) {
    NSApp.mainMenu = menu()
    desk.openEditor = { [weak self] bundle in self?.openEditor(bundle) }
  }

  static let renderTo = ProcessInfo.processInfo.environment["SCRAWL_DESK_RENDER"].map { URL(filePath: $0) }

  func applicationDidFinishLaunching(_: Notification) {
    launched = true
    if let out = Self.renderTo {
      Task { await renderDesk(to: out) }
      return
    }
    showDesk()
    desk.start()
    // Nothing is fetched while Studio sits behind other apps; coming back catches up at once.
    NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.desk.active = true }
    }
    NotificationCenter.default.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.desk.active = false }
    }
    if !waiting.isEmpty {
      desk.newFilm(with: waiting)
      waiting = []
    }
  }

  /// Files given to the app: dropped on its icon, `open -a`, Scrawl's Open in Studio.
  func application(_: NSApplication, open urls: [URL]) {
    guard Self.renderTo == nil else { return }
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

  /// Quitting while a film is being made asks first, and stops it (and its director) if so.
  func applicationShouldTerminate(_: NSApplication) -> NSApplication.TerminateReply {
    guard desk.making else { return .terminateNow }
    let alert = NSAlert()
    alert.messageText = "A film is being made"
    alert.informativeText = "Quitting stops it. The last film made in its folder stays as it was."
    alert.addButton(withTitle: "Keep Making")
    alert.addButton(withTitle: "Stop and Quit")
    guard alert.runModal() == .alertSecondButtonReturn else { return .terminateCancel }
    desk.stopMaking(now: true)
    return .terminateNow
  }

  /// The desk as a picture: the films listed, the one `SCRAWL_DESK_FILM` names chosen.
  private func renderDesk(to out: URL) async {
    desk.toolsMissing = !ScrawlTool.present
    await desk.refresh()
    if let path = ProcessInfo.processInfo.environment["SCRAWL_DESK_FILM"],
       let film = desk.films.first(where: { $0.path == path }) {
      desk.select(film)
    }
    try? await Task.sleep(for: .milliseconds(1500))
    if let error = ProcessInfo.processInfo.environment["SCRAWL_DESK_ERROR"] { desk.error = error }
    let window = makeDeskWindow()
    let height = ProcessInfo.processInfo.environment["SCRAWL_DESK_RENDER_HEIGHT"].flatMap(Double.init) ?? 760
    window.setFrame(NSRect(x: 0, y: 0, width: 1180, height: height), display: false)
    window.layoutIfNeeded()
    try? await Task.sleep(for: .milliseconds(1200))
    if let view = window.contentView, let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) {
      view.cacheDisplay(in: view.bounds, to: rep)
      try? rep.representation(using: .png, properties: [:])?.write(to: out)
    }
    exit(0)
  }

  private func makeDeskWindow() -> NSWindow {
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
    let host = NSHostingView(rootView: DeskView(model: desk))
    host.safeAreaRegions = []
    window.contentView = host
    return window
  }

  @objc func showDesk() {
    if deskWindow == nil {
      let window = makeDeskWindow()
      window.setFrameAutosaveName("ScrawlStudioDesk")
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

  /// Studio's editor for a recording's look: its camera, frame, world and sound. A recording
  /// already open comes to the front instead of opening twice.
  func openEditor(_ bundle: String) {
    if let open = editors[bundle] {
      open.bringToFront()
      return
    }
    guard !desk.opening.contains(bundle) else { return }
    guard FileManager.default.fileExists(atPath: bundle) else {
      desk.error = "That recording is gone from \(bundle)"
      return
    }
    desk.opening.insert(bundle)
    Task.detached {
      do {
        let host = try StudioHost(bundle: bundle)
        guard let first = host.firstLine(), !first.isEmpty else {
          await MainActor.run {
            self.desk.opening.remove(bundle)
            self.desk.error = "Studio could not open that recording: its editor stopped before showing it"
          }
          return
        }
        await MainActor.run {
          self.desk.opening.remove(bundle)
          let window = StudioWindow(host: host, first: first)
          window.onClose = { [weak self] in self?.editors[bundle] = nil }
          self.editors[bundle] = window
          window.showHosted()
        }
      } catch {
        await MainActor.run {
          self.desk.opening.remove(bundle)
          self.desk.error = "Studio could not open that recording: \(error.localizedDescription)"
        }
      }
    }
  }

  @objc func stopMaking() { desk.stopMaking(now: false) }
  @objc func makeFilm() { desk.make() }
  @objc func revealFilm() { desk.reveal() }
  @objc func trashFilm() { desk.trashCurrent() }

  func validateMenuItem(_ item: NSMenuItem) -> Bool {
    switch item.action {
    case #selector(stopMaking): desk.making
    case #selector(makeFilm): !desk.making && desk.canMake
    case #selector(revealFilm), #selector(trashFilm): desk.dir != nil
    default: true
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
    fileMenu.addItem(item("Make the Video", #selector(makeFilm), "\r", target: self))
    fileMenu.addItem(item("Stop Making", #selector(stopMaking), ".", target: self))
    fileMenu.addItem(.separator())
    fileMenu.addItem(item("Show Film in Finder", #selector(revealFilm), "r", [.command, .option], target: self))
    fileMenu.addItem(item("Move Film to Trash…", #selector(trashFilm), target: self))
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
    didSet {
      guard brief != oldValue, !loading else { return }
      scheduleSave()
      if result != nil { changedSinceMade = true }
    }
  }
  @Published var making = false
  /// The film being made (the desk can show another meanwhile).
  @Published var makingDir: URL?
  /// The brief changed after its film was made: the film shows the old one.
  @Published var changedSinceMade = false
  /// Recordings whose editor window is opening.
  @Published var opening: Set<String> = []
  /// Narrows the sidebar's films and recordings.
  @Published var filter = ""
  /// Studio's `scrawl` is missing from the app: nothing can be listed or made.
  @Published var toolsMissing = false
  /// Studio is the app in front; behind others it stops looking for new films and recordings.
  var active = true {
    didSet { if active, !oldValue { Task { await refresh() } } }
  }
  private var makePID: Int32?
  private var stopped = false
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
    toolsMissing = !ScrawlTool.present
    Task { await refresh() }
    // Films and presets an agent makes from a shell show up here too.
    refresher = Timer.scheduledTimer(withTimeInterval: 4, repeats: true) { [weak self] _ in
      Task { @MainActor in
        guard let self, self.active else { return }
        await self.refreshRecordings()
        await self.refreshFilms()
        await self.refreshPresets()
      }
    }
    focusWords += 1
  }

  /// Whether there is anything to make a film from.
  var canMake: Bool {
    !brief.words.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !brief.materials.isEmpty
  }

  /// Whether the desk shows the film being made.
  var showsMaking: Bool { making && (makingDir == nil || makingDir?.path == dir?.path) }

  var current: DeskFilm? { films.first { $0.path == dir?.path } }

  var shownFilms: [DeskFilm] {
    let q = filter.trimmingCharacters(in: .whitespaces)
    return q.isEmpty ? films : films.filter { $0.title.localizedCaseInsensitiveContains(q) }
  }

  var shownRecordings: [DeskRecording] {
    let q = filter.trimmingCharacters(in: .whitespaces)
    return q.isEmpty ? recordings : recordings.filter {
      $0.title.localizedCaseInsensitiveContains(q) || ($0.words?.localizedCaseInsensitiveContains(q) ?? false)
    }
  }

  /// The material's file on disk (a copy is kept in the film's folder, a recording where it is).
  func file(_ m: DeskMaterial) -> URL {
    m.path.hasPrefix("/") ? URL(filePath: m.path) : (dir?.appending(path: m.path) ?? URL(filePath: m.path))
  }

  func missing(_ m: DeskMaterial) -> Bool { !FileManager.default.fileExists(atPath: file(m).path) }

  func holds(_ path: String) -> Bool { brief.materials.contains { $0.path == path } }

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

  /// A new film, holding `urls` if any. With nothing to hold and an empty film already on the
  /// desk, that one is used rather than leaving another empty folder behind.
  func newFilm(with urls: [URL]) {
    if urls.isEmpty, dir != nil, !canMake, result == nil, !showsMaking {
      focusWords += 1
      return
    }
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
      changedSinceMade = false
      justRecorded = nil
      focusWords += 1
      await refreshFilms()
    }
  }

  func reveal() {
    guard let dir else { return }
    let film = dir.appending(path: "film.mp4")
    NSWorkspace.shared.activateFileViewerSelecting([FileManager.default.fileExists(atPath: film.path) ? film : dir])
  }

  func trashCurrent() {
    guard let film = current ?? dir.map({ DeskFilm(path: $0.path, title: brief.words.isEmpty ? $0.lastPathComponent : String(brief.words.prefix(60)), createdMs: 0, film: nil, materials: brief.materials.count) }) else { return }
    trash(film)
  }

  /// Moves a film's folder to the Trash, after asking. Its recordings stay where they are: a film
  /// holds only references to them, and copies of everything else.
  func trash(_ film: DeskFilm) {
    if makingDir?.path == film.path, making {
      error = "That film is being made: stop it first (⌘.)"
      return
    }
    let alert = NSAlert()
    alert.messageText = "Move “\(film.title)” to the Trash?"
    alert.informativeText = "Its folder goes to the Trash: the brief, the score, the copies of what you dropped in, and the film. Scrawl's recordings stay where they are. You can put it back from the Trash."
    alert.addButton(withTitle: "Move to Trash")
    alert.addButton(withTitle: "Cancel")
    guard alert.runModal() == .alertFirstButtonReturn else { return }
    let url = URL(filePath: film.path)
    Task {
      if dir?.path == film.path {
        saveTask?.cancel()
        saveTask = nil
      }
      do {
        try await NSWorkspace.shared.recycle([url])
      } catch {
        self.error = "Couldn't move it to the Trash: \(error.localizedDescription)"
        return
      }
      if dir?.path == film.path {
        loading = true
        dir = nil
        brief = DeskBrief()
        loading = false
        result = nil
        changedSinceMade = false
      }
      await refreshFilms()
      focusWords += 1
    }
  }

  /// Moves a material one place earlier (-1) or later (+1): the film uses them in this order.
  func move(_ material: DeskMaterial, by step: Int) {
    guard let i = brief.materials.firstIndex(of: material) else { return }
    let j = i + step
    guard brief.materials.indices.contains(j) else { return }
    brief.materials.swapAt(i, j)
  }

  /// Puts `material` before `target` (a drag on the desk).
  func move(_ material: DeskMaterial, before target: DeskMaterial) {
    guard material != target, let from = brief.materials.firstIndex(of: material) else { return }
    var list = brief.materials
    let m = list.remove(at: from)
    let to = list.firstIndex(of: target) ?? list.count
    list.insert(m, at: to)
    brief.materials = list
  }

  /// A moved or renamed file found again: the film uses it where it is now.
  func locate(_ material: DeskMaterial) {
    let panel = NSOpenPanel()
    panel.canChooseDirectories = material.kind == "recording"
    panel.canChooseFiles = true
    panel.allowsMultipleSelection = false
    panel.prompt = "Use This"
    panel.message = "Where is \(URL(filePath: material.path).lastPathComponent) now?"
    guard panel.runModal() == .OK, let url = panel.url,
          let i = brief.materials.firstIndex(of: material) else { return }
    brief.materials[i].path = url.path
  }

  func select(_ film: DeskFilm) {
    guard film.path != dir?.path else { return }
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
    // Written after the film was: what's on the desk isn't what the film shows.
    let briefDate = try? FileManager.default.attributesOfItem(atPath: dir.appending(path: "brief.json").path)[.modificationDate] as? Date
    changedSinceMade = (briefDate ?? .distantPast) > made.addingTimeInterval(2)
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
    // A recording already in the film isn't added twice.
    let urls = urls.filter { !holds($0.path) }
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
    guard canMake else {
      error = "Nothing to make a film from yet: write what it is, or drop something in"
      focusWords += 1
      return
    }
    let gone = brief.materials.filter(missing)
    guard gone.isEmpty else {
      error = (gone.count == 1 ? "\(URL(filePath: gone[0].path).lastPathComponent) is missing" : "\(gone.count) things are missing: \(gone.map { URL(filePath: $0.path).lastPathComponent }.joined(separator: ", "))")
        + ". Right-click it to find it again, or take it out of the film."
      return
    }
    making = true
    stopped = false
    status = "Starting"
    progress = nil
    error = nil
    Task {
      defer {
        making = false
        makingDir = nil
        makePID = nil
        progress = nil
      }
      guard let dir = await ensureFilm() else { return }
      makingDir = dir
      await flushSave(force: true)
      var failed: String?
      let status = await ScrawlTool.stream(["film", "make", dir.path, "--json"], started: { [weak self] pid in
        self?.makePID = pid
      }) { [weak self] line in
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
          // Only onto the desk if it still shows this film; otherwise it's there when chosen.
          guard self.dir?.path == dir.path else { return }
          self.result = DeskResult(
            film: URL(filePath: summary.film), idea: summary.idea, lengthMs: summary.lengthMs, notes: summary.notes,
            rows: summary.rows, breakMs: summary.breakMs, shape: summary.shape, made: Date(),
            directedBy: summary.directedBy?.preset, directorNotes: summary.directedBy?.notes.map { URL(filePath: $0) }
          )
          self.changedSinceMade = false
        }
      }
      if stopped {
        if self.dir?.path == dir.path { error = "Stopped. The last film made here is as it was." }
      } else if status != 0 || failed != nil {
        let why = failed ?? "The film could not be made"
        if self.dir?.path == dir.path {
          error = why
        } else {
          error = "“\(films.first { $0.path == dir.path }?.title ?? dir.lastPathComponent)” could not be made: \(why)"
        }
      }
      await refreshFilms()
    }
  }

  /// Stops the film being made, and its director with it; `now` waits until they're told (the
  /// app is quitting, and a stop sent later would never go).
  func stopMaking(now: Bool = false) {
    guard making, let pid = makePID else { return }
    stopped = true
    status = "Stopping"
    if now { stopTree(pid) } else { Task.detached { stopTree(pid) } }
  }

  /// Shows the film being made.
  func showMaking() {
    guard let makingDir, let film = films.first(where: { $0.path == makingDir.path }) else { return }
    select(film)
  }

  func addJustRecorded() {
    guard let r = justRecorded else { return }
    justRecorded = nil
    add([URL(filePath: r.path)])
  }

  /// Copies the film somewhere the person chooses.
  func saveCopy(_ film: URL) {
    let panel = NSSavePanel()
    panel.allowedContentTypes = [.mpeg4Movie]
    let title = current?.title ?? "Film"
    panel.nameFieldStringValue = String(title.replacingOccurrences(of: "/", with: "-").prefix(80)) + ".mp4"
    panel.prompt = "Save"
    guard panel.runModal() == .OK, let url = panel.url,
          url.standardizedFileURL.path != film.standardizedFileURL.path else { return }
    do {
      if FileManager.default.fileExists(atPath: url.path) { try FileManager.default.removeItem(at: url) }
      try FileManager.default.copyItem(at: film, to: url)
      NSWorkspace.shared.activateFileViewerSelecting([url])
    } catch {
      self.error = "Couldn't save the copy: \(error.localizedDescription)"
    }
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
      .help("A new film (⌘N)")
      .padding(.horizontal, 14)
      .padding(.top, 44)
      .padding(.bottom, 8)

      HStack(spacing: 5) {
        Image(systemName: "magnifyingglass").foregroundStyle(.secondary).font(.system(size: 11))
        TextField("Filter films and recordings", text: $model.filter)
          .textFieldStyle(.plain)
          .font(.system(size: 12))
          .accessibilityLabel("Filter films and recordings")
        if !model.filter.isEmpty {
          Button { model.filter = "" } label: { Image(systemName: "xmark.circle.fill") }
            .buttonStyle(.plain).foregroundStyle(.secondary)
            .accessibilityLabel("Clear the filter")
        }
      }
      .padding(.horizontal, 8).padding(.vertical, 5)
      .background(RoundedRectangle(cornerRadius: 7).fill(Color.primary.opacity(0.06)))
      .padding(.horizontal, 10)
      .padding(.bottom, 4)

      ScrollView {
        LazyVStack(alignment: .leading, spacing: 2) {
          section("Films", count: model.films.count)
          if model.films.isEmpty {
            hint("Films you make are kept in Movies › Scrawl Studio.")
          } else if model.shownFilms.isEmpty {
            hint("No film matches “\(model.filter)”.")
          }
          ForEach(model.shownFilms) { film in
            DeskFilmRow(model: model, film: film)
              .padding(.horizontal, 4)
          }
          section("From Scrawl", count: model.recordings.count)
          if model.recordings.isEmpty {
            hint("Record with Scrawl's shortcut; recordings land here.")
          } else if model.shownRecordings.isEmpty {
            hint("No recording matches “\(model.filter)”.")
          }
          ForEach(model.shownRecordings) { r in
            DeskRecordingRow(
              recording: r, inFilm: model.holds(r.path), opening: model.opening.contains(r.path),
              add: { model.add([URL(filePath: r.path)]) }, edit: { model.openEditor(r.path) }
            )
            .padding(.horizontal, 4)
          }
        }
        .padding(.bottom, 12)
      }
    }
    .background(.thinMaterial)
  }

  private func hint(_ text: String) -> some View {
    Text(text)
      .font(.system(size: 11)).foregroundStyle(.secondary)
      .fixedSize(horizontal: false, vertical: true)
      .padding(.horizontal, 14).padding(.bottom, 8)
  }

  private func section(_ title: String, count: Int) -> some View {
    HStack {
      Text(title.uppercased())
      Spacer()
      if count > 0 { Text("\(count)").monospacedDigit() }
    }
    .font(.system(size: 10, weight: .semibold))
    .foregroundStyle(.secondary)
    .padding(.horizontal, 14)
    .padding(.top, 14)
    .padding(.bottom, 4)
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.isHeader)
  }

  static func when(_ ms: Int) -> String {
    let date = Date(timeIntervalSince1970: Double(ms) / 1000)
    return date.formatted(.relative(presentation: .named))
  }
}

/// A film in the sidebar: its first frame once made, a spinner while it's being made.
struct DeskFilmRow: View {
  @ObservedObject var model: DeskModel
  let film: DeskFilm

  private var chosen: Bool { model.dir?.path == film.path }
  private var beingMade: Bool { model.making && model.makingDir?.path == film.path }

  var body: some View {
    Button { model.select(film) } label: {
      HStack(spacing: 8) {
        ZStack {
          if let made = film.film {
            DeskThumb(path: made, size: CGSize(width: 34, height: 22))
          } else {
            Image(systemName: "doc.text").foregroundStyle(.secondary).frame(width: 34, height: 22)
          }
          if beingMade {
            RoundedRectangle(cornerRadius: 5).fill(.black.opacity(0.45)).frame(width: 34, height: 22)
            ProgressView().controlSize(.mini).tint(.white)
          }
        }
        VStack(alignment: .leading, spacing: 1) {
          Text(film.title).font(.system(size: 12, weight: .medium)).lineLimit(1)
          Text(beingMade ? "Being made…" : [DeskSidebar.when(film.createdMs), film.film == nil ? "not made yet" : nil, film.materials > 0 ? "\(film.materials) in it" : nil].compactMap { $0 }.joined(separator: " · "))
            .font(.system(size: 10)).foregroundStyle(.secondary).lineLimit(1)
        }
        Spacer(minLength: 0)
      }
      .padding(.horizontal, 10).padding(.vertical, 5)
      .background(RoundedRectangle(cornerRadius: 6).fill(chosen ? Color.studio.opacity(0.16) : .clear))
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .contextMenu {
      if let made = film.film {
        Button("Open the Film") { NSWorkspace.shared.open(URL(filePath: made)) }
      }
      Button("Show in Finder") {
        NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: film.film ?? film.path)])
      }
      Button("Open the Score") { NSWorkspace.shared.open(URL(filePath: film.path).appending(path: "score.md")) }
        .disabled(!FileManager.default.fileExists(atPath: URL(filePath: film.path).appending(path: "score.md").path))
      Divider()
      Button("Move to Trash…", role: .destructive) { model.trash(film) }
        .disabled(beingMade)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(film.title)
    .accessibilityValue(beingMade ? "Being made" : film.film == nil ? "Not made yet" : "Made \(DeskSidebar.when(film.createdMs))")
    .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
    .accessibilityAction(named: "Move to Trash") { model.trash(film) }
  }
}

struct DeskRecordingRow: View {
  let recording: DeskRecording
  /// Already in the film on the desk.
  var inFilm = false
  /// Its editor window is opening.
  var opening = false
  let add: () -> Void
  let edit: () -> Void
  @State private var hovering = false

  private var name: String { recording.words.map { "“\($0)”" } ?? recording.title }

  var body: some View {
    HStack(spacing: 8) {
      DeskThumb(path: recording.thumbnail, size: CGSize(width: 46, height: 30))
      VStack(alignment: .leading, spacing: 1) {
        // What was said tells captures of one window apart; the window's name goes under it.
        Text(name).font(.system(size: 12, weight: .medium)).lineLimit(1)
        Text([recording.words == nil ? nil : recording.title, clockText(recording.durationMs), DeskSidebar.when(recording.createdAtMs)].compactMap { $0 }.joined(separator: " · "))
          .font(.system(size: 10)).foregroundStyle(.secondary).lineLimit(1)
      }
      Spacer(minLength: 0)
      if opening {
        ProgressView().controlSize(.small).help("Opening Studio's editor…")
      } else if hovering {
        Button(action: edit) { Image(systemName: "slider.horizontal.3") }
          .buttonStyle(.borderless).help("Its look in Studio's editor: camera, frame, world, sound")
      }
      if inFilm {
        Image(systemName: "checkmark.circle.fill").foregroundStyle(Color.studio)
          .help("In this film")
      } else if hovering {
        Button(action: add) { Image(systemName: "plus.circle.fill") }
          .buttonStyle(.borderless).help("Add to this film")
      }
    }
    .padding(.horizontal, 10).padding(.vertical, 4)
    .background(RoundedRectangle(cornerRadius: 6).fill(hovering ? Color.primary.opacity(0.06) : .clear))
    .contentShape(Rectangle())
    .onHover { hovering = $0 }
    .onTapGesture(count: 2) { if !inFilm { add() } }
    .contextMenu {
      Button("Add to This Film", action: add).disabled(inFilm)
      Button("Open in Studio's Editor", action: edit)
      Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: recording.path)]) }
    }
    .onDrag { NSItemProvider(object: URL(filePath: recording.path) as NSURL) }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("Recording \(name)")
    .accessibilityValue("\(clockText(recording.durationMs)) long, \(DeskSidebar.when(recording.createdAtMs))\(inFilm ? ", in this film" : "")")
    .accessibilityAction(named: "Add to This Film", add)
    .accessibilityAction(named: "Open in Studio's Editor", edit)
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
    .accessibilityHidden(true)
  }

  static func load(_ path: String?, size: CGSize) async -> NSImage? {
    guard let path else { return nil }
    var url = URL(filePath: path)
    if url.pathExtension == "scrawl" {
      let sheet = url.appending(path: "contact-sheet.png")
      if FileManager.default.fileExists(atPath: sheet.path) { url = sheet }
    }
    guard FileManager.default.fileExists(atPath: url.path) else { return nil }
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
          .accessibilityAddTraits(.isHeader)

        if model.toolsMissing {
          StudioErrorBanner(text: "Studio can't find its tools (\(ScrawlTool.binary.path)). Install Scrawl Studio again with Scrawl's install script.")
        }

        if let fresh = model.justRecorded, !model.holds(fresh.path) {
          HStack(spacing: 10) {
            DeskThumb(path: fresh.thumbnail, size: CGSize(width: 46, height: 30))
            VStack(alignment: .leading, spacing: 1) {
              Text("Just recorded with Scrawl").font(.system(size: 11)).foregroundStyle(.secondary)
              Text(fresh.words.map { "“\($0)”" } ?? fresh.title).font(.system(size: 12, weight: .semibold)).lineLimit(1)
            }
            Spacer()
            Button("Add") { model.addJustRecorded() }.buttonStyle(.borderedProminent).controlSize(.small)
            Button { model.justRecorded = nil } label: { Image(systemName: "xmark") }.buttonStyle(.borderless)
              .accessibilityLabel("Dismiss")
          }
          .padding(10)
          .background(RoundedRectangle(cornerRadius: 10).fill(Color.studio.opacity(0.12)))
          .accessibilityElement(children: .contain)
          .accessibilityLabel("Just recorded with Scrawl")
        }

        VStack(alignment: .leading, spacing: 6) {
          ZStack(alignment: .topLeading) {
            if model.brief.words.isEmpty {
              Text(model.brief.preset == nil
                ? "What is it? One sentence is the idea.\nLines after it go on screen.\nEnd with what to do, and a name."
                : "Tell the director what you want: the idea, who it's for,\nwhat to show, how long, how it ends. Say it any way.")
                .font(.system(size: 14))
                .foregroundStyle(.secondary)
                .padding(.horizontal, 5)
                .padding(.vertical, 8)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
            TextEditor(text: $model.brief.words)
              .font(.system(size: 14))
              .scrollContentBackground(.hidden)
              .focused($wordsFocused)
              .frame(minHeight: 120, maxHeight: 220)
              .accessibilityLabel(model.brief.preset == nil ? "What the video is" : "The director's brief")
          }
          .padding(6)
          .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.05)))
          .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(wordsFocused ? Color.studio.opacity(0.6) : .clear, lineWidth: 1.5))
          HStack(alignment: .firstTextBaseline) {
            Text(model.brief.preset == nil
              ? "A line starting music: or look: sets the sound or the world, and isn't shown."
              : "Your words are the director's brief; the preset is how it makes films.")
              .font(.system(size: 11)).foregroundStyle(.secondary)
              .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 8)
            if !model.brief.words.isEmpty {
              Text(wordCount).font(.system(size: 11).monospacedDigit()).foregroundStyle(.secondary)
            }
          }
        }

        DeskMaterials(model: model, dropping: dropping)

        DeskOptions(model: model)

        DeskMakeButton(model: model)

        if let error = model.error {
          StudioErrorBanner(text: error, close: { model.error = nil })
        }
        Spacer(minLength: 20)
      }
      .padding(.horizontal, 24)
      .animation(.easeOut(duration: 0.15), value: model.error)
    }
    .onChange(of: model.focusWords) { _, _ in
      DispatchQueue.main.async { wordsFocused = true }
    }
    .onAppear { wordsFocused = true }
  }

  /// Words and, at three a second, about how long they take to read.
  private var wordCount: String {
    let n = model.brief.words.split { $0.isWhitespace }.count
    return "\(n) word\(n == 1 ? "" : "s") · ~\(max(1, Int((Double(n) / 3).rounded()))) s to read"
  }
}

/// Dragging a material over another puts it before that one.
private let materialType = UTType(exportedAs: "dev.kitlangton.scrawl.studio.material")

struct DeskMaterials: View {
  @ObservedObject var model: DeskModel
  let dropping: Bool
  @State private var dragged: DeskMaterial?

  private let columns = [GridItem(.adaptive(minimum: 96, maximum: 120), spacing: 10)]

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      if !model.brief.materials.isEmpty {
        HStack {
          Text("IN THIS FILM").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
            .accessibilityAddTraits(.isHeader)
          Spacer()
          if footage.count > 1 {
            Text("Used in this order; drag to change it").font(.system(size: 10)).foregroundStyle(.secondary)
          }
        }
        LazyVGrid(columns: columns, alignment: .leading, spacing: 10) {
          ForEach(model.brief.materials, id: \.self) { m in
            DeskMaterialTile(
              material: m,
              title: model.recordings.first { $0.path == m.path }.map { $0.words.map { "“\($0)”" } ?? $0.title },
              file: model.file(m).path,
              order: footage.count > 1 ? footage.firstIndex(of: m).map { $0 + 1 } : nil,
              missing: model.missing(m),
              opening: model.opening.contains(m.path),
              remove: { model.remove(m) },
              edit: m.kind == "recording" ? { model.openEditor(m.path) } : nil,
              setRole: { model.setRole(m, $0) },
              move: { model.move(m, by: $0) },
              locate: { model.locate(m) }
            )
            .onDrag {
              dragged = m
              let provider = NSItemProvider()
              provider.registerDataRepresentation(forTypeIdentifier: materialType.identifier, visibility: .ownProcess) { done in
                done(Data(m.path.utf8), nil)
                return nil
              }
              return provider
            }
            .onDrop(of: [materialType], delegate: MaterialDrop(target: m, dragged: $dragged, model: model))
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
              Text(dropping ? "Let go to add it" : "Drop anything here").font(.system(size: 13, weight: .semibold))
              Text("Recordings, clips, pictures, a song, notes · or click to choose (⌘O)").font(.system(size: 11)).foregroundStyle(.secondary)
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
      .disabled(model.adding)
      .accessibilityLabel("Add recordings, clips, pictures, a song or notes")
    }
  }

  private var footage: [DeskMaterial] { model.brief.materials.filter(\.footage) }
}

private struct MaterialDrop: DropDelegate {
  let target: DeskMaterial
  @Binding var dragged: DeskMaterial?
  let model: DeskModel

  func dropEntered(info _: DropInfo) {
    guard let dragged, dragged != target else { return }
    withAnimation(.easeOut(duration: 0.15)) { model.move(dragged, before: target) }
  }

  func dropUpdated(info _: DropInfo) -> DropProposal? { DropProposal(operation: .move) }

  func performDrop(info _: DropInfo) -> Bool {
    dragged = nil
    return true
  }
}

struct DeskMaterialTile: View {
  let material: DeskMaterial
  /// A recording's name from Scrawl's list, when it is there.
  var title: String? = nil
  /// Where its file is.
  let file: String
  /// Its place among the footage, when there's more than one.
  var order: Int? = nil
  var missing = false
  var opening = false
  let remove: () -> Void
  let edit: (() -> Void)?
  /// Makes it the before ("before"), the now ("now") or neither (nil).
  var setRole: ((String?) -> Void)? = nil
  var move: ((Int) -> Void)? = nil
  var locate: (() -> Void)? = nil
  @State private var hovering = false

  private var icon: String {
    switch material.kind {
    case "recording": "record.circle"
    case "video": "film"
    case "picture": "photo"
    case "song": "music.note"
    default: "doc.text"
    }
  }

  private var kindName: String {
    switch material.kind {
    case "recording": "Recording"
    case "video": "Clip"
    case "picture": "Picture"
    case "song": "Song"
    default: "Notes"
    }
  }

  private var name: String { title ?? URL(filePath: material.path).deletingPathExtension().lastPathComponent }

  var body: some View {
    VStack(alignment: .leading, spacing: 4) {
      ZStack(alignment: .topTrailing) {
        DeskThumb(path: file, size: CGSize(width: 104, height: 64))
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
          .overlay(alignment: .topLeading) {
            if let order {
              Text("\(order)")
                .font(.system(size: 9, weight: .bold).monospacedDigit())
                .foregroundStyle(.white)
                .frame(width: 16, height: 16)
                .background(Circle().fill(.black.opacity(0.6)))
                .padding(4)
            }
          }
          .overlay {
            if missing {
              ZStack {
                RoundedRectangle(cornerRadius: 5).fill(.black.opacity(0.6))
                VStack(spacing: 2) {
                  Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
                  Text("Missing").font(.system(size: 10, weight: .semibold)).foregroundStyle(.white)
                  if let locate {
                    Button("Find It…", action: locate).buttonStyle(.link).font(.system(size: 10))
                  }
                }
              }
            } else if opening {
              ZStack {
                RoundedRectangle(cornerRadius: 5).fill(.black.opacity(0.45))
                ProgressView().controlSize(.small).tint(.white)
              }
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
        Text(name)
          .font(.system(size: 10)).lineLimit(1).truncationMode(.middle)
        if let edit, hovering, !missing {
          Spacer(minLength: 0)
          Button(action: edit) { Image(systemName: "slider.horizontal.3").font(.system(size: 10)) }
            .buttonStyle(.borderless).help("Its look in Studio's editor")
        }
      }
      .frame(width: 104, alignment: .leading)
    }
    .contentShape(Rectangle())
    .onHover { hovering = $0 }
    .onTapGesture(count: 2) { if missing { locate?() } else { edit?() } }
    .help(missing ? "\(name) is gone from \(file)" : name)
    .contextMenu {
      if missing, let locate { Button("Find It Again…", action: locate) }
      if let edit, !missing { Button("Open in Studio's Editor", action: edit) }
      if !missing {
        Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: file)]) }
      }
      if let move {
        Divider()
        Button("Move Earlier") { move(-1) }
        Button("Move Later") { move(1) }
      }
      if let setRole, material.footage {
        Divider()
        Button("Use as the Before") { setRole("before") }.disabled(material.role == "before")
        Button("Use as the Now") { setRole("now") }.disabled(material.role == "now")
        if material.role != nil { Button("Neither Before nor Now") { setRole(nil) } }
      }
      Divider()
      Button("Take Out of the Film", action: remove)
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(kindName) \(name)")
    .accessibilityValue([order.map { "number \($0)" }, material.role.map { $0 == "now" ? "the now" : "the before" }, missing ? "missing" : nil].compactMap { $0 }.joined(separator: ", "))
    .accessibilityAction(named: "Open in Studio's Editor") { edit?() }
    .accessibilityAction(named: "Move Earlier") { move?(-1) }
    .accessibilityAction(named: "Move Later") { move?(1) }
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
          name("Labels")
          TextField("Before", text: label(0)).textFieldStyle(.roundedBorder).frame(width: 110)
            .accessibilityLabel("The before's label")
          TextField("Now", text: label(1)).textFieldStyle(.roundedBorder).frame(width: 110)
            .accessibilityLabel("The now's label")
          Text("in the film's language").font(.system(size: 11)).foregroundStyle(.secondary)
        }
      }
      HStack(spacing: 12) {
        name("Frame")
        Picker("Frame", selection: $model.brief.frame) {
          Text("Wide").tag("wide")
          Text("Tall").tag("tall")
          Text("Square").tag("square")
        }
        .pickerStyle(.segmented).labelsHidden().fixedSize()
        .help("Wide 16:9 for a page or a player, tall 9:16 for phones and stories, square for feeds")
      }
      HStack(spacing: 12) {
        name("Length")
        Picker("Length", selection: $model.brief.lengthS) {
          Text("Auto").tag(Int?.none).accessibilityLabel("As long as it needs")
          Text("6 s").tag(Int?.some(6))
          Text("15 s").tag(Int?.some(15))
          Text("30 s").tag(Int?.some(30))
          Text("60 s").tag(Int?.some(60))
        }
        .pickerStyle(.segmented).labelsHidden().fixedSize()
        .help("Auto: as long as the film needs. 6 s or less makes a sting")
      }
      HStack(spacing: 12) {
        name("Look")
        ForEach(looks, id: \.0) { look in
          let chosen = model.brief.look == look.0
          Button { model.brief.look = look.0 } label: {
            Circle()
              .fill(LinearGradient(colors: look.1, startPoint: .topLeading, endPoint: .bottomTrailing))
              .frame(width: 22, height: 22)
              .overlay(Circle().strokeBorder(chosen ? Color.studio : Color.primary.opacity(0.15), lineWidth: chosen ? 2.5 : 1))
          }
          .buttonStyle(.plain)
          .help(look.0.capitalized)
          .studioChoice("\(look.0.capitalized) look", selected: chosen)
        }
        Spacer()
        Toggle("Loop", isOn: $model.brief.loops)
          .toggleStyle(.switch).controlSize(.small)
          .help("The end leads back into the start, with no closing cards")
      }
      HStack(alignment: .top, spacing: 12) {
        name("Preset").padding(.top, 4)
        VStack(alignment: .leading, spacing: 4) {
          HStack(spacing: 8) {
            Picker("Preset", selection: $model.brief.preset) {
              Text("Studio's rules").tag(String?.none)
              ForEach(model.presets) { p in
                Text(p.name).tag(Optional(p.name))
              }
              // A preset this film names that's no longer on the list stays chosen, and says so.
              if let name = model.brief.preset, model.preset == nil {
                Text("\(name) (gone)").tag(Optional(name))
              }
            }
            .labelsHidden().pickerStyle(.menu).fixedSize()
            Button { model.addPreset() } label: { Image(systemName: "plus") }
              .buttonStyle(.borderless)
              .help("Add a preset: a file or folder of guidance, kept where it is and read at every Make")
              .accessibilityLabel("Add a preset")
            if let p = model.preset {
              Button { NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: p.path)]) } label: { Image(systemName: "folder") }
                .buttonStyle(.borderless).help("Show the preset in Finder")
                .accessibilityLabel("Show the preset in Finder")
              if !p.builtIn {
                Button { model.removePreset(p) } label: { Image(systemName: "minus") }
                  .buttonStyle(.borderless).help("Take it off the list; its files stay")
                  .accessibilityLabel("Take the preset off the list")
              }
            }
          }
          Text(presetLine).font(.system(size: 11)).foregroundStyle(model.brief.preset != nil && (model.preset == nil || model.preset?.holds.isEmpty == true) ? Color.orange : Color.secondary)
            .lineLimit(3)
            .fixedSize(horizontal: false, vertical: true)
        }
      }
    }
  }

  private func name(_ text: String) -> some View {
    Text(text).font(.system(size: 12)).foregroundStyle(.secondary).frame(width: 52, alignment: .leading)
      .accessibilityHidden(true)
  }

  private var presetLine: String {
    guard let name = model.brief.preset else {
      return "Studio's own rules: the template's numbers, fast, no agent."
    }
    guard let p = model.preset else { return "\(name) isn't in your presets any more: add it again with +, or choose another." }
    if p.holds.isEmpty { return "Its files are gone from \(p.path)." }
    return "Claude Code directs, following \(p.holds), read fresh at every Make."
  }
}

struct DeskMakeButton: View {
  @ObservedObject var model: DeskModel

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      if model.making && !model.showsMaking {
        // Another film is being made; this one waits its turn.
        HStack(spacing: 8) {
          ProgressView().controlSize(.small)
          Text("Making another film: \(model.status)").font(.system(size: 12)).foregroundStyle(.secondary).lineLimit(1)
          Spacer()
          Button("Show It") { model.showMaking() }.controlSize(.small)
          Button("Stop") { model.stopMaking() }.controlSize(.small)
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.05)))
      } else {
        HStack(spacing: 8) {
          Button { model.make() } label: {
            HStack(spacing: 10) {
              if model.showsMaking {
                if let p = model.progress {
                  ProgressView(value: p).progressViewStyle(.circular).controlSize(.small).tint(.white)
                  Text("Rendering \(Int(p * 100))%").monospacedDigit()
                } else {
                  ProgressView().controlSize(.small).tint(.white)
                  Text(model.status).lineLimit(1)
                }
              } else {
                Image(systemName: "sparkles")
                Text(model.result == nil ? "Make the video" : model.changedSinceMade ? "Make it again with the changes" : "Make it again")
              }
            }
            .font(.system(size: 14, weight: .semibold))
            .foregroundStyle(.white)
            .frame(maxWidth: .infinity)
            .padding(.vertical, 12)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color.studio.opacity(model.showsMaking || !model.canMake ? 0.6 : 1)))
            .contentShape(Rectangle())
          }
          .buttonStyle(.plain)
          .disabled(model.making || !model.canMake)
          .keyboardShortcut(.return, modifiers: .command)
          .help(model.canMake ? "Make the video (⌘↩)" : "Write what it is, or drop something in, first")
          .accessibilityLabel(model.showsMaking ? "Making the video" : model.result == nil ? "Make the video" : "Make it again")
          .accessibilityValue(model.showsMaking ? (model.progress.map { "\(Int($0 * 100)) percent" } ?? model.status) : "")
          if model.showsMaking {
            Button { model.stopMaking() } label: {
              Image(systemName: "stop.fill").font(.system(size: 13, weight: .semibold))
                .frame(width: 44).padding(.vertical, 12)
                .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.08)))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(model.status == "Stopping")
            .help("Stop making it (⌘.); the last film made here stays")
            .accessibilityLabel("Stop making the video")
            .transition(.move(edge: .trailing).combined(with: .opacity))
          }
        }
        if !model.canMake && !model.making {
          Text("Write what it is, or drop something in, to make a video.")
            .font(.system(size: 11)).foregroundStyle(.secondary)
        }
      }
    }
    .animation(.easeOut(duration: 0.15), value: model.showsMaking)
  }
}

struct DeskResultView: View {
  @ObservedObject var model: DeskModel
  @State private var aspect: CGFloat?

  var body: some View {
    if let result = model.result {
      ScrollView {
        VStack(alignment: .leading, spacing: 14) {
          DeskPlayer(url: result.film, stamp: result.made)
            .aspectRatio(aspect ?? briefAspect, contentMode: .fit)
            .frame(maxWidth: .infinity, maxHeight: 460)
            .clipShape(RoundedRectangle(cornerRadius: 10))
            .padding(.top, 40)
            .accessibilityLabel("The film, playing muted")
            .task(id: "\(result.film.path)@\(result.made.timeIntervalSince1970)") { aspect = await Self.aspect(of: result.film) }
          if model.changedSinceMade {
            HStack(spacing: 8) {
              Image(systemName: "arrow.triangle.2.circlepath").foregroundStyle(Color.studio)
              Text("You changed the film since this was made.").font(.system(size: 12))
              Spacer()
              Button("Make It Again") { model.make() }.controlSize(.small).disabled(model.making || !model.canMake)
            }
            .padding(8)
            .background(RoundedRectangle(cornerRadius: 8).fill(Color.studio.opacity(0.1)))
          }
          if !result.rows.isEmpty {
            DeskBeatStrip(rows: result.rows, length: result.lengthMs, breakMs: result.breakMs)
          }
          if !result.idea.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
              Text("THE IDEA").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
              Text(result.idea).font(.system(size: 14, weight: .medium)).textSelection(.enabled)
              Text("\(result.shape) · \(String(format: "%.1f", Double(result.lengthMs) / 1000)) s · \(result.directedBy.map { "directed by \($0)" } ?? "every cut on the beat")")
                .font(.system(size: 11)).foregroundStyle(.secondary)
            }
          }
          HStack(spacing: 8) {
            Button { NSWorkspace.shared.open(result.film) } label: { Label("Open", systemImage: "play.rectangle") }
              .help("Open the film in your video player, with sound")
            DeskShareButton(file: result.film)
            Button { model.saveCopy(result.film) } label: { Label("Save a Copy…", systemImage: "square.and.arrow.down") }
            DeskDragChip(file: result.film)
          }
          .controlSize(.regular)
          HStack(spacing: 8) {
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([result.film]) }
            Button("Open the Score") {
              NSWorkspace.shared.open(result.film.deletingLastPathComponent().appending(path: "score.md"))
            }
            .help("The video template's hand-over: the idea, the shape, every beat and how long it is, and the timing pass that is yours")
            if let notes = result.directorNotes {
              Button("Director's Notes") { NSWorkspace.shared.open(notes) }
                .help("What \(result.directedBy ?? "the director") changed from Studio's draft, and why")
            }
          }
          .controlSize(.small)
          if !result.notes.isEmpty {
            VStack(alignment: .leading, spacing: 5) {
              Text("NOTES").font(.system(size: 10, weight: .semibold)).foregroundStyle(.secondary)
              ForEach(result.notes, id: \.self) { note in
                let left = note.hasPrefix("Left out")
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                  Image(systemName: left ? "exclamationmark.triangle.fill" : "circle.fill")
                    .font(.system(size: left ? 10 : 4))
                    .foregroundStyle(left ? Color.orange : Color.secondary)
                    .accessibilityHidden(true)
                  Text(note).font(.system(size: 11)).foregroundStyle(left ? .primary : .secondary)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                }
              }
            }
          }
        }
        .padding(.horizontal, 24)
        .padding(.bottom, 24)
      }
    } else if model.showsMaking {
      VStack(spacing: 12) {
        ProgressView(value: model.progress).progressViewStyle(.linear).frame(width: 220)
        Text(model.progress.map { "Rendering \(Int($0 * 100))%" } ?? model.status)
          .font(.system(size: 13)).foregroundStyle(.secondary).monospacedDigit()
        Text("The film appears here when it's made.").font(.system(size: 11)).foregroundStyle(.secondary)
      }
      .frame(maxWidth: .infinity, maxHeight: .infinity)
      .accessibilityElement(children: .combine)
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

  private var briefAspect: CGFloat {
    switch model.brief.frame {
    case "tall": 9.0 / 16.0
    case "square": 1
    default: 16.0 / 9.0
    }
  }

  /// The film's own shape, which the brief may no longer say.
  static func aspect(of url: URL) async -> CGFloat? {
    guard let track = try? await AVURLAsset(url: url).loadTracks(withMediaType: .video).first,
          let size = try? await track.load(.naturalSize),
          let transform = try? await track.load(.preferredTransform) else { return nil }
    let shown = size.applying(transform)
    let (w, h) = (abs(shown.width), abs(shown.height))
    return w > 0 && h > 0 ? w / h : nil
  }

  private func step(_ n: String, _ title: String, _ detail: String) -> some View {
    HStack(alignment: .top, spacing: 10) {
      Text(n).font(.system(size: 12, weight: .bold)).foregroundStyle(.secondary)
        .frame(width: 20, height: 20).background(Circle().fill(Color.primary.opacity(0.07)))
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 2) {
        Text(title).font(.system(size: 13, weight: .semibold))
        Text(detail).font(.system(size: 12)).foregroundStyle(.secondary)
      }
    }
    .accessibilityElement(children: .combine)
  }
}

/// The system's share menu for a file (Mail, Messages, AirDrop, Notes…).
struct DeskShareButton: NSViewRepresentable {
  let file: URL

  final class Coordinator: NSObject {
    var file: URL
    init(file: URL) { self.file = file }
    @objc func share(_ sender: NSButton) {
      NSSharingServicePicker(items: [file]).show(relativeTo: sender.bounds, of: sender, preferredEdge: .minY)
    }
  }

  func makeCoordinator() -> Coordinator { Coordinator(file: file) }

  func makeNSView(context: Context) -> NSButton {
    let button = NSButton(title: "Share…", image: NSImage(systemSymbolName: "square.and.arrow.up", accessibilityDescription: nil)!,
                          target: context.coordinator, action: #selector(Coordinator.share(_:)))
    button.bezelStyle = .push
    button.imagePosition = .imageLeading
    button.setAccessibilityLabel("Share the film")
    return button
  }

  func updateNSView(_: NSButton, context: Context) { context.coordinator.file = file }
}

/// A handle to drag the film out: into Finder, Mail, Slack, a browser's upload.
struct DeskDragChip: View {
  let file: URL

  var body: some View {
    Label("Drag", systemImage: "hand.draw")
      .font(.system(size: 12))
      .padding(.horizontal, 9).padding(.vertical, 4)
      .background(RoundedRectangle(cornerRadius: 6).strokeBorder(Color.primary.opacity(0.2), style: StrokeStyle(lineWidth: 1, dash: [3, 2])))
      .contentShape(Rectangle())
      .onDrag { NSItemProvider(contentsOf: file) ?? NSItemProvider(object: file as NSURL) }
      .help("Drag the film into Finder, an email or a chat")
      .accessibilityHidden(true)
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
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("The film's beats")
    .accessibilityValue("\(rows.count) beats over \(String(format: "%.1f", Double(length) / 1000)) seconds\(breakMs.map { String(format: ", the break at %.1f seconds", Double($0) / 1000) } ?? "")")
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
