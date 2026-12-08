//
//  JSONViewerWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class JSONViewerWindowController: ValueViewerWindowController {
    @discardableResult
    static func open(session: ValueEditSession, columnName: String?) -> JSONViewerWindowController {
        let title: String
        if let columnName {
            title = String(format: String(localized: "JSON: %@"), columnName)
        } else {
            title = String(localized: "JSON Viewer")
        }

        let controller = JSONViewerWindowController()
        controller.present(
            identifier: "json-viewer",
            title: title,
            autosaveName: "JSONViewerWindow",
            session: session.isEditable ? session : nil
        ) { dismiss in
            JSONViewerWindowContent(session: session, onDismiss: dismiss)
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

private struct JSONViewerWindowContent: View {
    @ObservedObject var session: ValueEditSession
    let onDismiss: () -> Void

    var body: some View {
        JSONViewerView(text: $session.draft, isEditable: session.canCommit)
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
