//
//  JSONViewerWindowController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

@MainActor
internal final class JSONViewerWindowController: ValueViewerWindowController {
    @discardableResult
    static func open(
        session: ValueEditSession,
        columnName: String?,
        subtitle: String? = nil,
        ordersFront: Bool = true
    ) -> JSONViewerWindowController {
        let modes = CurrentValueSubject<Int, Never>(
            JSONViewerView.modeIndex(AppSettingsManager.shared.editor.jsonViewerPreferredMode)
        )
        let controller = JSONViewerWindowController()
        controller.present(
            identifier: "json-viewer",
            title: columnName ?? String(localized: "JSON"),
            subtitle: subtitle,
            autosaveName: "JSONViewerWindow",
            session: session.isEditable ? session : nil,
            toolbar: modeToolbar(identifier: "json-viewer", titles: JSONViewerView.modeTitles, selection: modes),
            ordersFront: ordersFront
        ) { dismiss in
            JSONViewerWindowContent(session: session, modes: modes, onDismiss: dismiss)
        }
        return controller
    }

    // Nil when staging would write back what is stored. A NULL baseline reads as empty text, so an empty value leaves
    // the cell NULL rather than writing an empty string over it.
    nonisolated static func valueToCommit(saved: String, baseline: String?) -> String? {
        guard JsonReindenter.normalize(saved) != JsonReindenter.normalize(baseline ?? "") else { return nil }
        return JsonReindenter.staged(saved, keepingLayoutOf: baseline)
    }
}

extension ValueViewerWindowController {
    // A value window's views (Text and Tree, Image and Hex) switch from its toolbar, not from a bar in the content.
    static func modeToolbar(
        identifier: String,
        titles: [String],
        selection: CurrentValueSubject<Int, Never>,
        trailing: [SecondaryWindowToolbar.Item] = []
    ) -> SecondaryWindowToolbar {
        var items: [SecondaryWindowToolbar.Item] = [
            .modes(identifier: "\(identifier).mode", label: String(localized: "View"), titles: titles, selection: selection),
        ]
        if !trailing.isEmpty {
            items.append(.flexibleSpace)
            items.append(contentsOf: trailing)
        }
        return SecondaryWindowToolbar(identifier: "\(identifier).toolbar", items: items)
    }
}

private struct JSONViewerWindowContent: View {
    @ObservedObject var session: ValueEditSession
    let modes: CurrentValueSubject<Int, Never>
    let onDismiss: () -> Void

    var body: some View {
        JSONViewerView(text: $session.draft, isEditable: session.canCommit, chrome: .window(modes: modes))
            .safeAreaInset(edge: .top, spacing: 0) {
                ValueRowGoneNotice(session: session)
            }
            // Escape drops the edit, as Cancel does in every value editor.
            .onExitCommand {
                session.cancel()
                onDismiss()
            }
    }
}
