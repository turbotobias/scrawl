import AppKit
import SwiftUI

// Controls Studio's editor and desk share, made to be read aloud and worked from the keyboard:
// a slider says its name and its value as words and goes back to its default; a section folds
// away and remembers it; an error stays up, whole, until it is read.

/// A named slider. VoiceOver reads its name and the value as shown ("1.8×", "Smooth"), not a bare
/// percentage. Double-click the name, or use its menu, to put it back to `reset`.
struct StudioSlider: View {
  let label: String
  @Binding var value: Double
  let range: ClosedRange<Double>
  let shown: String
  /// Its default; nil: no reset.
  var reset: Double? = nil
  var about: String = ""

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      HStack {
        Text(label)
        Spacer()
        Text(shown).foregroundStyle(.secondary).monospacedDigit()
      }
      .font(.callout)
      .contentShape(Rectangle())
      .onTapGesture(count: 2) { putBack() }
      .accessibilityHidden(true)
      Slider(value: $value, in: range.lowerBound...max(range.lowerBound + 0.001, range.upperBound))
        .controlSize(.small)
        .accessibilityLabel(label)
        .accessibilityValue(shown)
        .accessibilityHint(about)
    }
    .help(tip)
    .contextMenu {
      if let reset {
        Button("Reset \(label)") { putBack() }.disabled(abs(value - reset) < 1e-9)
      }
    }
    .accessibilityElement(children: .contain)
    .accessibilityAction(named: "Reset to default") { putBack() }
  }

  private var tip: String {
    let what = about.isEmpty ? "" : about.prefix(1).uppercased() + about.dropFirst()
    guard reset != nil else { return what }
    return what.isEmpty ? "Double-click the name to reset" : "\(what). Double-click the name to reset."
  }

  private func putBack() {
    guard let reset else { return }
    value = min(range.upperBound, max(range.lowerBound, reset))
  }
}

/// An inspector section that folds away. Which ones are folded is kept between windows and
/// launches; a folded one shows a line of what it holds.
struct InspectorSection<Trailing: View, Content: View>: View {
  let title: String
  let id: String
  let summary: String
  let trailing: () -> Trailing
  let content: () -> Content
  @AppStorage("studio.folded") private var foldedList = ""

  init(title: String, id: String, summary: String = "", @ViewBuilder trailing: @escaping () -> Trailing,
       @ViewBuilder content: @escaping () -> Content) {
    self.title = title
    self.id = id
    self.summary = summary
    self.trailing = trailing
    self.content = content
  }

  private var folded: Bool { foldedList.split(separator: ",").contains(Substring(id)) }

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      HStack(spacing: 6) {
        Button(action: toggle) {
          HStack(spacing: 5) {
            Image(systemName: "chevron.right")
              .font(.system(size: 9, weight: .bold))
              .rotationEffect(.degrees(folded ? 0 : 90))
              .foregroundStyle(.secondary)
              .frame(width: 10)
            Text(title).font(.system(size: 11, weight: .semibold)).foregroundStyle(.secondary).textCase(.uppercase)
            if folded, !summary.isEmpty {
              Text(summary).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            }
            Spacer(minLength: 0)
          }
          .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityValue(folded ? (summary.isEmpty ? "Folded" : "Folded, \(summary)") : "Open")
        .accessibilityHint(folded ? "Opens the section" : "Folds the section away")
        .help(folded ? "Show \(title)" : "Fold \(title) away")
        trailing()
      }
      if !folded {
        content()
      }
    }
    .accessibilityElement(children: .contain)
  }

  private func toggle() {
    var ids = foldedList.split(separator: ",").map(String.init)
    if folded { ids.removeAll { $0 == id } } else { ids.append(id) }
    withAnimation(.easeOut(duration: 0.15)) { foldedList = ids.joined(separator: ",") }
  }
}

extension InspectorSection where Trailing == EmptyView {
  init(_ title: String, id: String, summary: String = "", @ViewBuilder content: @escaping () -> Content) {
    self.init(title: title, id: id, summary: summary, trailing: { EmptyView() }, content: content)
  }
}

/// An error kept on screen, whole and selectable, until it is closed or the next change clears it.
struct StudioErrorBanner: View {
  let text: String
  var close: (() -> Void)? = nil
  var action: (title: String, run: () -> Void)? = nil

  var body: some View {
    HStack(alignment: .top, spacing: 8) {
      Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
        .accessibilityHidden(true)
      Text(text)
        .font(.callout)
        .textSelection(.enabled)
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
      if let action {
        Button(action.title, action: action.run).controlSize(.small)
      }
      if let close {
        Button(action: close) { Image(systemName: "xmark") }
          .buttonStyle(.borderless)
          .accessibilityLabel("Dismiss")
          .help("Dismiss")
      }
    }
    .padding(10)
    .background(RoundedRectangle(cornerRadius: 8).fill(Color.orange.opacity(0.13)))
    .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Color.orange.opacity(0.35)))
    .accessibilityElement(children: .combine)
    .accessibilityAddTraits(.isStaticText)
    .accessibilityLabel("Problem: \(text)")
  }
}

extension View {
  /// The pointer a drag here would use (an edge resizes), set while the mouse is over it.
  func studioCursor(_ cursor: NSCursor) -> some View {
    onHover { inside in
      if inside { cursor.push() } else { NSCursor.pop() }
    }
  }

  /// A swatch's name and whether it is the chosen one, for VoiceOver (a colour alone says nothing).
  func studioChoice(_ name: String, selected: Bool) -> some View {
    accessibilityLabel(name)
      .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
  }
}

/// A key and what it does, for the shortcut sheets.
struct StudioKey: Identifiable {
  let keys: String
  let does: String
  var id: String { keys }
}

/// The shortcuts of a window, shown from its keyboard button.
struct StudioKeysView: View {
  let title: String
  let keys: [StudioKey]

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      Text(title).font(.headline)
      Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 5) {
        ForEach(keys) { key in
          GridRow {
            Text(key.keys).font(.system(.callout, design: .rounded).weight(.semibold)).monospacedDigit()
              .frame(minWidth: 70, alignment: .trailing)
            Text(key.does).font(.callout).foregroundStyle(.secondary)
          }
          .accessibilityElement(children: .combine)
        }
      }
    }
    .padding(16)
    .frame(width: 360)
  }
}

extension JSONValue {
  /// From what JSONSerialization made.
  init?(any: Any?) {
    switch any {
    case nil, is NSNull: return nil
    case let n as NSNumber:
      // A JSON true/false comes as a CFBoolean.
      if CFGetTypeID(n) == CFBooleanGetTypeID() { self = .bool(n.boolValue) } else { self = .number(n.doubleValue) }
    case let s as String: self = .string(s)
    case let a as [Any]: self = .array(a.compactMap { JSONValue(any: $0) })
    case let o as [String: Any]: self = .object(o.compactMapValues { JSONValue(any: $0) })
    default: return nil
    }
  }
}
