import AppKit
import ImageIO
import SwiftUI

// Settings › Home, the page Scrawl opens on: ways to start a capture, how many were made each
// day lately, and the latest captures with what to do with each. Rust reads the captures
// (`src/home.rs`) and does what's asked: {"action":"record"}, {"action":"choose-target"},
// {"action":"capture","op":"copy"|"inspect"|"studio"|"fix"|"reveal","path":"…"},
// {"action":"show-captures"}.

struct SettingsHome: Decodable, Equatable {
  var recent: [SettingsRecent] = []
  /// When each capture of the last 14 days was made (ms since 1970).
  var times: [Double] = []
  var total = 0
  var studio = false
  var improve = false
  /// A capture just copied.
  var copied: String?
  /// A capture Studio is opening.
  var opening: String?
}

extension SettingsHome {
  /// For renders without real captures.
  static var sample: SettingsHome {
    let now = Date().timeIntervalSince1970 * 1000
    let hour = 3_600_000.0
    let titles = [("Safari", "the pay button runs out of its window on a narrow screen"), ("Xcode", "this list jumps when I scroll back up"),
                  ("Figma", nil), ("iPhone", "the sheet covers the keyboard"), ("Terminal", "this error after the build"), ("Notes", nil)]
    return SettingsHome(
      recent: titles.enumerated().map { index, item in
        SettingsRecent(path: "/tmp/sample-\(index).scrawl", createdAtMs: now - Double(index * index + 1) * hour * 0.7, title: item.0,
                       words: item.1, durationMs: Double(8 + index * 7) * 1000, frames: 3 + index, thumbnail: nil, sentTo: nil, video: true)
      },
      times: (0..<40).map { now - Double(($0 * 7919) % 300) * hour },
      total: 86, studio: true, improve: true, copied: "/tmp/sample-1.scrawl", opening: nil
    )
  }
}

struct SettingsRecent: Decodable, Equatable, Identifiable {
  var path: String
  var createdAtMs: Double
  var title: String
  var words: String?
  var durationMs: Double
  var frames: Int
  var thumbnail: String?
  var sentTo: String?
  var video: Bool

  var id: String { path }
}

struct HomePane: View {
  @ObservedObject var model: SettingsModel
  @Environment(\.settingsTheme) private var theme

  private var home: SettingsHome { model.state.home ?? SettingsHome() }
  private var recordLabel: String { model.state.shortcuts.first { $0.kind == "record" }?.label ?? "⌥⇧S" }

  var body: some View {
    VStack(alignment: .leading, spacing: 14) {
      if let missing {
        banner(missing)
      }
      HStack(spacing: 10) {
        HomeAction(symbol: "record.circle.fill", tint: Color(red: 1, green: 0.27, blue: 0.23), title: "Record", keys: recordLabel) {
          model.act("record")
        }
        .help("Record the screen. Press \(recordLabel) again to finish.")
        HomeAction(symbol: "macwindow", tint: Color(red: 0.36, green: 0.55, blue: 1), title: "Choose", keys: nil) {
          model.act("choose-target")
        }
        .help("Choose a window, an area or a screen to record")
      }
      ActivityStrip(times: home.times, total: home.total, size: model.state.capturesSize)
      HStack {
        Text("Recent")
          .font(.system(size: 13, weight: .semibold))
          .foregroundStyle(theme.text)
        Spacer()
        if home.total > 0 {
          SettingsButton(title: "Show All") { model.act("show-captures") }
        }
      }
      if home.recent.isEmpty {
        empty
      } else {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
          ForEach(home.recent) { recent in
            RecentCard(model: model, recent: recent, home: home)
          }
        }
      }
    }
    .padding(.bottom, SettingsMetrics.inset)
  }

  /// A required permission that's off.
  private var missing: String? {
    let names = ["screen-recording": "Screen Recording", "microphone": "Microphone", "accessibility": "Accessibility"]
    return model.state.permissions.first { $0.required && !$0.granted }.flatMap { names[$0.permission] }
  }

  private func banner(_ name: String) -> some View {
    HStack(spacing: 10) {
      Image(systemName: "exclamationmark.triangle.fill")
        .foregroundStyle(Color(red: 1, green: 0.62, blue: 0.2))
      Text("\(name) is off")
        .font(.system(size: 13, weight: .medium))
        .foregroundStyle(theme.text)
      Spacer()
      SettingsButton(title: "Turn On") { model.pane = .permissions }
    }
    .padding(.horizontal, 12)
    .frame(height: 40)
    .background(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).fill(Color(red: 1, green: 0.62, blue: 0.2).opacity(0.12)))
  }

  private var empty: some View {
    VStack(spacing: 10) {
      HomeKeys(label: recordLabel, size: 15)
      Text("Your captures show up here.")
        .font(.system(size: 12))
        .foregroundStyle(theme.secondary)
    }
    .frame(maxWidth: .infinity)
    .frame(height: 120)
    .background(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).fill(theme.group))
    .overlay(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).strokeBorder(theme.groupLine, lineWidth: 1))
  }
}

/// One way to start: an icon, a word and its shortcut.
private struct HomeAction: View {
  @Environment(\.settingsTheme) private var theme
  let symbol: String
  let tint: Color
  let title: String
  let keys: String?
  let action: () -> Void
  @State private var hover = false

  var body: some View {
    Button(action: action) {
      HStack(spacing: 10) {
        Image(systemName: symbol)
          .font(.system(size: 22, weight: .medium))
          .foregroundStyle(tint)
          .frame(width: 26)
        Text(title)
          .font(.system(size: 14, weight: .semibold))
          .foregroundStyle(theme.text)
          .lineLimit(1)
          .fixedSize()
        Spacer(minLength: 4)
        if let keys { HomeKeys(label: keys, size: 10) }
      }
      .padding(.horizontal, 12)
      .frame(height: 52)
      .frame(maxWidth: .infinity)
      .background(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).fill(hover ? theme.selection : theme.group))
      .overlay(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).strokeBorder(theme.groupLine, lineWidth: 1))
      .contentShape(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous))
    }
    .buttonStyle(.plain)
    .onHover { hover = $0 }
  }
}

/// A shortcut's keys as small keycaps.
struct HomeKeys: View {
  @Environment(\.settingsTheme) private var theme
  let label: String
  var size: CGFloat = 11

  var body: some View {
    HStack(spacing: 3) {
      ForEach(Array(label.enumerated()), id: \.offset) { _, key in
        Text(String(key))
          .font(.system(size: size, weight: .semibold))
          .foregroundStyle(theme.secondary)
          .frame(minWidth: size * 1.7, minHeight: size * 1.7)
          .background(RoundedRectangle(cornerRadius: size * 0.4, style: .continuous).fill(theme.key))
          .overlay(RoundedRectangle(cornerRadius: size * 0.4, style: .continuous).strokeBorder(theme.keyLine, lineWidth: 1))
      }
    }
  }
}

/// Captures made each of the last 14 days, today at the right.
private struct ActivityStrip: View {
  @Environment(\.settingsTheme) private var theme
  let times: [Double]
  let total: Int
  let size: String?

  private static let days = 14

  private var counts: [(day: Date, count: Int)] {
    let calendar = Calendar.current
    let today = calendar.startOfDay(for: Date())
    return (0..<Self.days).reversed().map { back in
      let day = calendar.date(byAdding: .day, value: -back, to: today) ?? today
      let count = times.filter { calendar.isDate(Date(timeIntervalSince1970: $0 / 1000), inSameDayAs: day) }.count
      return (day, count)
    }
  }

  var body: some View {
    let counts = counts
    let most = max(1, counts.map(\.count).max() ?? 1)
    let recent = counts.map(\.count).reduce(0, +)
    HStack(alignment: .bottom, spacing: 14) {
      HStack(alignment: .bottom, spacing: 3) {
        ForEach(Array(counts.enumerated()), id: \.offset) { index, day in
          RoundedRectangle(cornerRadius: 2, style: .continuous)
            .fill(index == counts.count - 1 ? theme.accent : theme.accent.opacity(day.count > 0 ? 0.55 : 0.12))
            .frame(width: 9, height: day.count > 0 ? max(4, 30 * CGFloat(day.count) / CGFloat(most)) : 3)
            .help("\(day.day.formatted(.dateTime.weekday(.abbreviated).month(.abbreviated).day())): \(day.count) \(day.count == 1 ? "capture" : "captures")")
        }
      }
      .frame(height: 30, alignment: .bottom)
      VStack(alignment: .leading, spacing: 2) {
        Text("\(recent)")
          .font(.system(size: 18, weight: .semibold).monospacedDigit())
          .foregroundStyle(theme.text)
        Text("in 2 weeks")
          .font(.system(size: 11))
          .foregroundStyle(theme.secondary)
      }
      Spacer(minLength: 0)
      VStack(alignment: .trailing, spacing: 2) {
        Text("\(total)")
          .font(.system(size: 18, weight: .semibold).monospacedDigit())
          .foregroundStyle(theme.text)
        Text(size.map { "kept · \($0)" } ?? "kept")
          .font(.system(size: 11).monospacedDigit())
          .foregroundStyle(theme.secondary)
      }
    }
    .padding(.horizontal, 12)
    .padding(.vertical, 10)
    .background(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).fill(theme.group))
    .overlay(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).strokeBorder(theme.groupLine, lineWidth: 1))
  }
}

/// A capture: its contact sheet, what it was of and when, what was said, and what to do with it.
private struct RecentCard: View {
  @ObservedObject var model: SettingsModel
  @Environment(\.settingsTheme) private var theme
  let recent: SettingsRecent
  let home: SettingsHome
  @State private var hover = false

  var body: some View {
    VStack(alignment: .leading, spacing: 7) {
      Button { act("inspect") } label: { thumbnail }
        .buttonStyle(.plain)
        .help("Open the capture")
      VStack(alignment: .leading, spacing: 1) {
        HStack(spacing: 4) {
          Text(recent.title)
            .font(.system(size: 13, weight: .semibold))
            .foregroundStyle(theme.text)
            .lineLimit(1)
          Spacer(minLength: 4)
          Text(ago)
            .font(.system(size: 11).monospacedDigit())
            .foregroundStyle(theme.secondary)
            .fixedSize()
        }
        Text(recent.words.map { "“\($0)”" } ?? recent.sentTo.map { "→ \($0)" } ?? "No narration")
          .font(.system(size: 11))
          .foregroundStyle(theme.secondary)
          .lineLimit(1)
      }
      HStack(spacing: 2) {
        let copied = home.copied == recent.path
        CardButton(symbol: copied ? "checkmark" : "doc.on.clipboard", help: copied ? "Copied" : "Copy for your agent (paste with ⌘V)", tint: copied ? theme.positive : nil) { act("copy") }
        if home.studio && recent.video {
          CardButton(symbol: "film", help: "Open in Studio", busy: home.opening == recent.path) { act("studio") }
        }
        if home.improve && recent.words != nil {
          CardButton(symbol: "character.cursor.ibeam", help: "Fix words") { act("fix") }
        }
        Spacer(minLength: 0)
        CardButton(symbol: "folder", help: "Show in Finder") { act("reveal") }
      }
    }
    .padding(8)
    .background(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).fill(theme.group))
    .overlay(RoundedRectangle(cornerRadius: SettingsMetrics.radius, style: .continuous).strokeBorder(hover ? theme.controlLine : theme.groupLine, lineWidth: 1))
    .onHover { hover = $0 }
  }

  private var thumbnail: some View {
    Color.black.opacity(0.25)
      .aspectRatio(16 / 10, contentMode: .fit)
      .overlay {
        if let image = Thumbnails.image(recent.thumbnail) {
          Image(nsImage: image).resizable().interpolation(.high).aspectRatio(contentMode: .fill)
        } else {
          Image(systemName: "photo").foregroundStyle(theme.tertiary)
        }
      }
      .overlay(alignment: .bottomLeading) {
        HStack(spacing: 4) {
          Text(clock(recent.durationMs))
          if recent.frames > 0 {
            Text("·")
            Image(systemName: "square.grid.2x2.fill").font(.system(size: 8))
            Text("\(recent.frames)")
          }
        }
        .font(.system(size: 10, weight: .semibold).monospacedDigit())
        .foregroundStyle(.white)
        .padding(.horizontal, 6)
        .frame(height: 18)
        .background(Capsule().fill(Color.black.opacity(0.55)))
        .padding(5)
      }
      .clipShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
      .contentShape(RoundedRectangle(cornerRadius: 7, style: .continuous))
  }

  private func act(_ op: String) {
    model.act("capture", ["op": op, "path": recent.path])
  }

  private var ago: String {
    let seconds = Date().timeIntervalSince1970 - recent.createdAtMs / 1000
    switch seconds {
    case ..<60: return "now"
    case ..<3600: return "\(Int(seconds / 60))m"
    case ..<86400: return "\(Int(seconds / 3600))h"
    case ..<(7 * 86400): return "\(Int(seconds / 86400))d"
    default:
      return Date(timeIntervalSince1970: recent.createdAtMs / 1000).formatted(.dateTime.month(.abbreviated).day())
    }
  }

  private func clock(_ ms: Double) -> String {
    let total = Int((ms / 1000).rounded())
    return String(format: "%d:%02d", total / 60, total % 60)
  }
}

/// A small icon button on a card, with a spinner while what it started is on its way.
private struct CardButton: View {
  @Environment(\.settingsTheme) private var theme
  let symbol: String
  let help: String
  var busy = false
  var tint: Color?
  let action: () -> Void
  @State private var hover = false

  var body: some View {
    Button(action: action) {
      ZStack {
        if busy {
          ProgressView().controlSize(.mini)
        } else {
          Image(systemName: symbol)
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(tint ?? (hover ? theme.text : theme.secondary))
        }
      }
      .frame(width: 26, height: 22)
      .background(RoundedRectangle(cornerRadius: 6, style: .continuous).fill(hover ? theme.control : .clear))
      .contentShape(Rectangle())
    }
    .buttonStyle(.plain)
    .disabled(busy)
    .onHover { hover = $0 }
    .help(help)
  }
}

/// Contact sheets drawn small, read once per file version.
enum Thumbnails {
  private static let cache = NSCache<NSString, NSImage>()

  static func image(_ path: String?) -> NSImage? {
    guard let path else { return nil }
    let modified = (try? FileManager.default.attributesOfItem(atPath: path)[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
    let key = "\(path)#\(modified)" as NSString
    if let image = cache.object(forKey: key) { return image }
    guard let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil),
          let image = CGImageSourceCreateThumbnailAtIndex(source, 0, [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceThumbnailMaxPixelSize: 480,
            kCGImageSourceCreateThumbnailWithTransform: true,
          ] as CFDictionary)
    else { return nil }
    let made = NSImage(cgImage: image, size: NSSize(width: image.width, height: image.height))
    cache.setObject(made, forKey: key)
    return made
  }
}
