//
//  PluginDiagnosticSheet.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProHTTP
import TableProPluginKit

struct PluginDiagnosticItem: Identifiable, Equatable {
    let id = UUID()
    let diagnostic: PluginDiagnostic
    let connectionTarget: String
    let username: String

    @MainActor
    static func classify(
        error: Error,
        connection: DatabaseConnection,
        username: String
    ) -> PluginDiagnosticItem? {
        guard let diagnostic = PluginManager.shared.diagnose(error: error, for: connection.type) else {
            return nil
        }
        return PluginDiagnosticItem(
            diagnostic: diagnostic,
            connectionTarget: connection.hostIsPlaceholder
                ? connection.connectionSubtitle
                : "\(connection.host):\(connection.port)/\(connection.database)",
            username: username
        )
    }
}

struct PluginDiagnosticSheet: View {
    let item: PluginDiagnosticItem
    let onDismiss: () -> Void

    private static let issuesURL = URL(string: "https://github.com/TableProApp/TablePro/issues")

    // A failure with its fixes, on the sheet scaffold: the steps as a list, the details in the code well, Copy beside
    // them, and Report Issue as the secondary way out.
    var body: some View {
        DialogScaffold(item.diagnostic.title, lead: item.diagnostic.message) {
            VStack(alignment: .leading, spacing: 12) {
                if !item.diagnostic.suggestedActions.isEmpty {
                    actionList
                }
                VStack(alignment: .leading, spacing: 6) {
                    Text(String(localized: "Diagnostic Info"))
                        .font(.headline)
                    CodeWell(diagnosticText, font: .system(.callout, design: .monospaced))
                        .accessibilityIdentifier("plugin-diagnostic-info")
                }
            }
        } auxiliary: {
            Button(String(localized: "Copy Diagnostic Info")) {
                ClipboardService.shared.writeText(diagnosticText)
            }
            .secondaryActionStyle()
        } actions: {
            if item.diagnostic.supportURL != nil || Self.issuesURL != nil {
                Button(String(localized: "Report Issue…")) {
                    let supportPage = item.diagnostic.supportURL.flatMap { WebPageOpener.page($0.absoluteString, scope: .https) }
                    if let url = supportPage ?? Self.issuesURL {
                        WebPageOpener.open(url, scope: .https)
                    }
                }
                .secondaryActionStyle()
            }
            Button(String(localized: "Close"), action: onDismiss)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
        }
        .fittedSheet(minWidth: 460, idealWidth: 540)
    }

    private var actionList: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(String(localized: "Suggested Actions"))
                .font(.headline)
            ForEach(Array(item.diagnostic.suggestedActions.enumerated()), id: \.offset) { index, action in
                Text(verbatim: "\(index + 1). \(action)")
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var diagnosticText: String {
        var lines = [
            "Target:  \(item.connectionTarget)",
            "User:    \(item.username)",
            "Error:   \(item.diagnostic.message)"
        ]
        for entry in item.diagnostic.diagnosticInfo {
            lines.append("\(entry.label): \(entry.value)")
        }
        return lines.joined(separator: "\n")
    }
}
