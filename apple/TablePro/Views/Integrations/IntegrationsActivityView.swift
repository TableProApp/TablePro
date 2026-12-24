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
                IntegrationsActivityLogPane(section: $section)
            case .connectedClients:
                IntegrationsConnectedClientsPane(section: $section)
            }
        }
        .navigationTitle(String(localized: "MCP Activity"))
        .secondaryWindowToolbar {
            ToolbarItem(placement: .principal) { IntegrationsActivitySwitcher(section: $section) }
        }
    }
}

// In the toolbar from macOS 14; before it each pane puts it at the leading edge of its own bar.
struct IntegrationsActivitySwitcher: View {
    @Binding var section: IntegrationsActivitySection

    var body: some View {
        Picker(String(localized: "View"), selection: $section) {
            ForEach(IntegrationsActivitySection.allCases) { section in
                Text(section.title).tag(section)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .fixedSize()
        .accessibilityIdentifier("mcp-activity-view")
    }
}
