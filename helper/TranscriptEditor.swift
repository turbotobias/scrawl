import AppKit

/// `scrawl-helper transcript-editor [--render FILE.png]`: Improve Transcript. Reads one JSON line
/// on stdin, `{"text":"…","names":["Keawloon"],"title":"…"}`, and shows the words in a text view
/// to fix in place: select what was misheard and type what was said. Approved names are
/// underlined. Save (⌘S or ⌘↩) writes `{"action":"save","text":"…"}`; Cancel, Esc or closing
/// the window writes `{"action":"cancel"}`; then it exits. With `--render` it draws the window
/// with that input to a PNG and exits, for checking the layout.
enum TranscriptEditor {
  static func run(arguments: [String]) -> Never {
    let line = readLine() ?? "{}"
    let input = (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any] ?? [:]
    let editor = TranscriptEditorWindow(
      text: input["text"] as? String ?? "",
      names: input["names"] as? [String] ?? [],
      title: input["title"] as? String
    )
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    if let path = option("--render", in: arguments) {
      MainActor.assumeIsolated { editor.render(to: URL(filePath: path)) }
      exit(0)
    }
    app.delegate = editor
    withExtendedLifetime(editor) { app.run() }
    exit(0)
  }
}

final class TranscriptEditorWindow: NSObject, NSApplicationDelegate, NSWindowDelegate, NSTextViewDelegate {
  let text: String
  let names: [String]
  let subtitle: String?
  private var window: NSWindow?
  private var textView: NSTextView?
  private var saveButton: NSButton?
  private var finished = false
  private lazy var keys = HelperWindowKeys(window: { [weak self] in self?.window })

  init(text: String, names: [String], title: String?) {
    self.text = text
    self.names = names
    self.subtitle = title
  }

  func applicationDidFinishLaunching(_: Notification) {
    let window = makeWindow()
    window.delegate = self
    window.center()
    self.window = window
    keys.bringForward(window)
    if let textView {
      window.makeFirstResponder(textView)
      textView.setSelectedRange(NSRange(location: 0, length: 0))
    }
  }

  @MainActor func render(to url: URL) {
    let window = makeWindow()
    window.layoutIfNeeded()
    guard let view = window.contentView, let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
    view.cacheDisplay(in: view.bounds, to: rep)
    try? rep.representation(using: .png, properties: [:])?.write(to: url)
  }

  private func makeWindow() -> NSWindow {
    let window = NSWindow(
      contentRect: NSRect(x: 0, y: 0, width: 680, height: 460),
      styleMask: [.titled, .closable, .resizable, .miniaturizable],
      backing: .buffered,
      defer: false
    )
    window.title = "Improve Transcript"
    window.subtitle = subtitle ?? ""
    window.minSize = NSSize(width: 460, height: 300)
    window.isReleasedWhenClosed = false

    let hint = NSTextField(wrappingLabelWithString: "Select what was misheard and type what you said. Names you fix are remembered for next time.")
    hint.font = .systemFont(ofSize: 12)
    hint.textColor = .secondaryLabelColor

    let scroll = NSTextView.scrollableTextView()
    scroll.borderType = .noBorder
    scroll.drawsBackground = false
    let textView = scroll.documentView as! NSTextView
    textView.isRichText = false
    textView.allowsUndo = true
    textView.isAutomaticSpellingCorrectionEnabled = false
    textView.isAutomaticTextReplacementEnabled = false
    textView.isAutomaticQuoteSubstitutionEnabled = false
    textView.isAutomaticDashSubstitutionEnabled = false
    textView.font = .systemFont(ofSize: 15)
    textView.textContainerInset = NSSize(width: 14, height: 12)
    let paragraph = NSMutableParagraphStyle()
    paragraph.lineSpacing = 4
    textView.defaultParagraphStyle = paragraph
    textView.typingAttributes = [.font: NSFont.systemFont(ofSize: 15), .paragraphStyle: paragraph, .foregroundColor: NSColor.labelColor]
    textView.string = text
    textView.delegate = self
    self.textView = textView
    underlineNames()

    let box = NSBox()
    box.boxType = .custom
    box.cornerRadius = 8
    box.borderColor = .separatorColor
    box.borderWidth = 1
    box.fillColor = .textBackgroundColor
    box.contentViewMargins = .zero
    box.contentView = scroll

    let cancel = NSButton(title: "Cancel", target: self, action: #selector(cancel(_:)))
    cancel.keyEquivalent = "\u{1b}"
    let save = NSButton(title: "Save", target: self, action: #selector(save(_:)))
    save.keyEquivalent = "s"
    save.keyEquivalentModifierMask = .command
    save.bezelColor = .controlAccentColor
    save.hasDestructiveAction = false
    self.saveButton = save
    let buttons = NSStackView(views: [NSView(), cancel, save])
    buttons.orientation = .horizontal
    buttons.spacing = 10

    let stack = NSStackView(views: [hint, box, buttons])
    stack.orientation = .vertical
    stack.alignment = .leading
    stack.spacing = 12
    stack.edgeInsets = NSEdgeInsets(top: 16, left: 20, bottom: 18, right: 20)
    stack.translatesAutoresizingMaskIntoConstraints = false
    let content = WindowFill()
    content.addSubview(stack)
    NSLayoutConstraint.activate([
      stack.leadingAnchor.constraint(equalTo: content.leadingAnchor),
      stack.trailingAnchor.constraint(equalTo: content.trailingAnchor),
      stack.topAnchor.constraint(equalTo: content.topAnchor),
      stack.bottomAnchor.constraint(equalTo: content.bottomAnchor),
      box.leadingAnchor.constraint(equalTo: stack.leadingAnchor, constant: 20),
      box.trailingAnchor.constraint(equalTo: stack.trailingAnchor, constant: -20),
      hint.trailingAnchor.constraint(equalTo: stack.trailingAnchor, constant: -20),
      buttons.leadingAnchor.constraint(equalTo: stack.leadingAnchor, constant: 20),
      buttons.trailingAnchor.constraint(equalTo: stack.trailingAnchor, constant: -20),
      save.widthAnchor.constraint(greaterThanOrEqualToConstant: 84),
      cancel.widthAnchor.constraint(greaterThanOrEqualToConstant: 84),
    ])
    box.setContentHuggingPriority(.defaultLow, for: .vertical)
    window.contentView = content
    // Not `defaultButtonCell`: that would make Save answer to Return instead of ⌘S (⌘↩ is
    // handled in `doCommandBy`).
    return window
  }

  /// Underlines each approved name where the text spells it.
  private func underlineNames() {
    guard let storage = textView?.textStorage else { return }
    let whole = NSRange(location: 0, length: storage.length)
    storage.removeAttribute(.underlineStyle, range: whole)
    storage.removeAttribute(.underlineColor, range: whole)
    let string = storage.string as NSString
    for name in names where !name.isEmpty {
      var search = NSRange(location: 0, length: string.length)
      while true {
        let found = string.range(of: name, options: [.caseInsensitive], range: search)
        if found.location == NSNotFound { break }
        storage.addAttributes([.underlineStyle: NSUnderlineStyle.single.rawValue, .underlineColor: NSColor.controlAccentColor], range: found)
        let next = found.location + found.length
        search = NSRange(location: next, length: string.length - next)
      }
    }
  }

  func textDidChange(_: Notification) { underlineNames() }

  func textView(_: NSTextView, doCommandBy selector: Selector) -> Bool {
    // ⌘↩ saves; Return alone stays a new line.
    if selector == #selector(NSResponder.insertNewline(_:)), NSApp.currentEvent?.modifierFlags.contains(.command) == true {
      save(nil)
      return true
    }
    return false
  }

  @objc func save(_: Any?) {
    guard !finished else { return }
    finished = true
    saveButton?.title = "Saving…"
    saveButton?.isEnabled = false
    emit(["action": "save", "text": textView?.string ?? text])
    finish()
  }

  @objc func cancel(_: Any?) {
    guard !finished else { return }
    finished = true
    emit(["action": "cancel"])
    finish()
  }

  func windowWillClose(_: Notification) {
    if !finished {
      finished = true
      emit(["action": "cancel"])
    }
    keys.handBack()
    exit(0)
  }

  private func finish() {
    keys.handBack()
    // Let the button show it's saving before the window goes.
    DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { exit(0) }
  }
}

/// The window's background, drawn by the view itself so `--render` shows the hint and buttons.
private final class WindowFill: NSView {
  override func draw(_ dirtyRect: NSRect) {
    NSColor.windowBackgroundColor.setFill()
    dirtyRect.fill()
  }
}
