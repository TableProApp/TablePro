//
//  LiveMessageInspectorView.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// The tab, not its controller: Listen Again gives the tab a new one.
struct LiveMessageInspectorSource: Equatable {
    let tabId: UUID
}

struct LiveMessageTabInspector: View {
    let tabId: UUID
    @ObservedObject private var sessions = LiveMessageSessions.shared

    var body: some View {
        if let controller = sessions.controller(forTab: tabId) {
            LiveMessageInspectorView(controller: controller)
        } else {
            UnavailableStateView(
                String(localized: "No Message Selected"),
                systemImage: "dot.radiowaves.left.and.right",
                description: Text(String(localized: "Select a message to read its payload."))
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }
}

// The selected message in full: its facts, then the payload in the code viewer, pretty-printed when it is JSON, so a
// long payload the table cuts can be read, searched and copied.
struct LiveMessageInspectorView: View {
    @ObservedObject var controller: LiveMessageController

    var body: some View {
        if let entry = controller.selectedEntry, entry.message != nil {
            VStack(alignment: .leading, spacing: 0) {
                InspectorInfoSection(title: String(localized: "Message")) {
                    ForEach(facts(of: entry), id: \.label) { fact in
                        InspectorInfoRow(label: fact.label, value: fact.value)
                    }
                }
                .padding(.horizontal, InspectorMetrics.horizontalInset)
                .padding(.vertical, 12)
                CodeViewer(
                    LiveMessagePayloadText.readable(LiveMessageExport.value(of: .payload, in: entry)),
                    databaseType: .postgresql,
                    layout: .wrapped,
                    highlighting: .json,
                    accessibilityIdentifier: "live-message-payload"
                )
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("live-message-inspector")
        } else {
            UnavailableStateView(
                String(localized: "No Message Selected"),
                systemImage: "dot.radiowaves.left.and.right",
                description: Text(String(localized: "Select a message to read its payload."))
            )
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    // The time in this Mac's clock and calendar, as the list shows it; Copy and Export keep ISO 8601.
    private func facts(of entry: LiveMessageEntry) -> [(label: String, value: String)] {
        LiveMessageExport.columns(for: controller.kind)
            .filter { $0 != .payload }
            .map { column in
                if column == .time, let message = entry.message {
                    return (column.title, LiveMessagePayloadText.timeText(message.timestamp))
                }
                return (column.title, LiveMessageExport.value(of: column, in: entry))
            }
            .filter { !$0.value.isEmpty }
    }
}

enum LiveMessagePayloadText {
    static func timeText(_ date: Date) -> String {
        date.formatted(.dateTime.year().month().day().hour().minute().second().secondFraction(.fractional(3)))
    }

    // JSON reads as indented JSON; anything else as it arrived.
    static func readable(_ payload: String) -> String {
        guard let data = payload.data(using: .utf8),
              let object = try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]),
              object is [String: Any] || object is [Any],
              let pretty = try? JSONSerialization.data(withJSONObject: object, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]),
              let text = String(data: pretty, encoding: .utf8)
        else { return payload }
        return text
    }
}
