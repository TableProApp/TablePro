//
//  SidebarHostingCellView.swift
//  TablePro
//

import AppKit
import SwiftUI

/// A source list cell whose content is a SwiftUI row.
///
/// The hosting view is created once and its root swapped on reuse, so the row keeps its own state
/// instead of being rebuilt on every scroll.
///
/// No emphasis is threaded through: AppKit publishes `backgroundStyle` into the hosted view's
/// environment as `backgroundProminence`, and every semantic foreground reads it, so a selected row
/// switches to the selected-content colour on its own. Only an explicitly tinted glyph needs help,
/// which is what `selectionAwareTint` is for. `SelectionAwareRow` passes the style on for macOS 13.
internal class SidebarHostingCellView<Row: View>: NSTableCellView {
    private var hosting: NSHostingView<SelectionAwareRow<Row>>?

    /// The inset between the row's own bounds and its content. Both lists use the same value, which
    /// they did not before: one inset by 2pt and the other by 1pt, so the two tabs of a single
    /// sidebar drew their rows at different heights.
    internal static var contentInset: CGFloat { 1 }

    internal var hostedView: NSView? { hosting }

    override internal var backgroundStyle: NSView.BackgroundStyle {
        didSet {
            guard let hosting else { return }
            let isEmphasized = SelectionAwareRow<Row>.isEmphasized(backgroundStyle)
            guard hosting.rootView.isEmphasized != isEmphasized else { return }
            hosting.rootView.isEmphasized = isEmphasized
        }
    }

    internal func update(rootView: Row) {
        if let hosting {
            hosting.rootView.row = rootView
            applyContentVisibility()
            return
        }
        let view = NSHostingView(rootView: SelectionAwareRow(
            row: rootView, isEmphasized: SelectionAwareRow<Row>.isEmphasized(backgroundStyle)
        ))
        view.sizingOptions = []
        view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(view)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: leadingAnchor),
            view.trailingAnchor.constraint(equalTo: trailingAnchor),
            view.topAnchor.constraint(equalTo: topAnchor, constant: Self.contentInset),
            view.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -Self.contentInset),
        ])
        hosting = view
        applyContentVisibility()
    }

    /// Overridden by a cell that can put something else in the row's place, such as a rename field.
    internal func applyContentVisibility() {}

    internal func setHostedContentHidden(_ isHidden: Bool) {
        hosting?.isHidden = isHidden
    }

    override internal func accessibilityPerformShowMenu() -> Bool {
        showEnclosingRowContextMenu() || super.accessibilityPerformShowMenu()
    }
}
