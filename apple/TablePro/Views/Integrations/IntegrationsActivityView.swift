//
//  IntegrationsActivityView.swift
//  TablePro
//

import SwiftUI

enum IntegrationsActivitySection: String, Hashable, CaseIterable, Identifiable {
    case activityLog
    case connectedClients

    var id: String { rawValue }

    var title: String {
        switch self {
        case .activityLog:
            String(localized: "Activity Log")
        case .connectedClients:
            String(localized: "Connected Clients")
        }
    }
}

// Two views of one window, so a segmented switcher in the toolbar picks between them; a sidebar of two one-row
// sections only took width from the log (design.md: a segmented picker for a mode).
struct IntegrationsActivityContent: View {
    @State private var section = IntegrationsActivitySection.activityLog

    var body: some View {
        Group {
            switch section {
            case .activityLog:
                IntegrationsActivityLogPane()
            case .connectedClients:
                IntegrationsConnectedClientsPane()
            }
        }
        .navigationTitle(String(localized: "MCP Activity"))
        .toolbar {
            ToolbarItem(placement: .principal) {
                Picker(String(localized: "View"), selection: $section) {
                    ForEach(IntegrationsActivitySection.allCases) { section in
                        Text(section.title).tag(section)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .accessibilityIdentifier("mcp-activity-view")
            }
        }
    }
}
