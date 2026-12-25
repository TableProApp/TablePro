//
//  SelectionAwareTint.swift
//  TablePro
//

import AppKit
import SwiftUI

/// Content drawn on a prominent selection fill has to switch to the selected-content
/// colour, the way `NSColor.alternateSelectedControlTextColor` does in AppKit. A tint
/// left at the accent colour renders accent-on-accent and disappears.
enum SelectionAwareTintResolver {
    @available(macOS 14.0, *)
    static func color(standard: Color, prominence: BackgroundProminence) -> Color {
        color(standard: standard, isProminent: prominence == .increased)
    }

    /// The prominence-free form, so the rule stays testable where `BackgroundProminence`
    /// (macOS 14) cannot be named.
    static func color(standard: Color, isProminent: Bool) -> Color {
        isProminent ? .emphasizedSelectionLabel : standard
    }
}

@available(macOS 14.0, *)
private struct SelectionAwareTint: ViewModifier {
    let standard: Color
    @Environment(\.backgroundProminence) private var backgroundProminence

    func body(content: Content) -> some View {
        content.foregroundStyle(
            SelectionAwareTintResolver.color(standard: standard, prominence: backgroundProminence)
        )
    }
}

private struct RowEmphasisKey: EnvironmentKey {
    static let defaultValue = false
}

private extension EnvironmentValues {
    var isOnEmphasizedRow: Bool {
        get { self[RowEmphasisKey.self] }
        set { self[RowEmphasisKey.self] = newValue }
    }
}

/// The root of a table cell that hosts a SwiftUI row. macOS 13 turns the row's semantic colours white on a selection but
/// has no `backgroundProminence` to tell a tint about it, so the cell passes its own `backgroundStyle` down.
struct SelectionAwareRow<Row: View>: View {
    var row: Row
    var isEmphasized = false

    var body: some View {
        row.environment(\.isOnEmphasizedRow, isEmphasized)
    }

    /// Always false from macOS 14, where SwiftUI reads the style itself and a second answer would only redraw the row.
    static func isEmphasized(_ style: NSView.BackgroundStyle) -> Bool {
        if #available(macOS 14.0, *) { return false }
        return style == .emphasized
    }
}

private struct RowEmphasisTint: ViewModifier {
    let standard: Color
    @Environment(\.isOnEmphasizedRow) private var isOnEmphasizedRow

    func body(content: Content) -> some View {
        content.foregroundStyle(SelectionAwareTintResolver.color(standard: standard, isProminent: isOnEmphasizedRow))
    }
}

extension View {
    /// Tints content with `color`, switching to the selected-content colour when the view
    /// sits on a prominent selection background.
    /// On macOS 13 the row has to sit in a `SelectionAwareRow`. Anywhere else the tint stays at its standard colour.
    @ViewBuilder
    func selectionAwareTint(_ color: Color) -> some View {
        if #available(macOS 14.0, *) {
            modifier(SelectionAwareTint(standard: color))
        } else {
            modifier(RowEmphasisTint(standard: color))
        }
    }
}
