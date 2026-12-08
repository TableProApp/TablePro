//
//  TextViewerWindowController.swift
//  TablePro
//

import AppKit
import SwiftUI

@MainActor
internal final class TextViewerWindowController: ValueViewerWindowController {
    @discardableResult
    static func open(session: ValueEditSession, columnName: String?) -> TextViewerWindowController {
        let title: String
        if let columnName {
            title = String(format: String(localized: "Text: %@"), columnName)
        } else {
            title = String(localized: "Text Viewer")
        }

        let controller = TextViewerWindowController()
        controller.present(
            identifier: "text-viewer",
            title: title,
            autosaveName: "TextViewerWindow",
            session: session.isEditable ? session : nil
        ) { dismiss in
            TextViewerWindowContent(session: session, onDismiss: dismiss)
        }
        return controller
    }
}

// The text stays here until the window closes or Command-S stages it, so typing never lands in the grid letter by letter.
private struct TextViewerWindowContent: View {
    @ObservedObject var session: ValueEditSession
    let onDismiss: () -> Void

    var body: some View {
        ValueSourceEditor(
            text: $session.draft,
            isEditable: session.canCommit,
            textContainerInset: NSSize(width: 8, height: 10)
        )
        .safeAreaInset(edge: .top, spacing: 0) {
            ValueRowGoneNotice(session: session)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            ValueLengthReadout(value: session.draft)
        }
        // Escape drops the edit, as Cancel does in every value editor.
        .onExitCommand {
            session.cancel()
            onDismiss()
        }
    }
}

// Shown once the page no longer holds the row: the text can still be read and copied, not staged.
struct ValueRowGoneNotice: View {
    @ObservedObject var session: ValueEditSession

    var body: some View {
        if session.isRowGone {
            NoticeBar(
                severity: .warning,
                message: String(localized: "This row is no longer on the page"),
                actions: [
                    PaneAction(String(localized: "Copy Value"), identifier: "value-window-copy-value") {
                        ClipboardService.shared.writeText(session.draft)
                    },
                ]
            )
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
    }
}
