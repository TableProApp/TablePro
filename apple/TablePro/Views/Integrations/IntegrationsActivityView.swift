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
        .modifier(IntegrationsActivitySwitcherPlacement(switcher: switcher))
    }

    private var switcher: some View {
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

// The toolbar reaches the window through scene bridging from macOS 14; before it the switcher sits over the pane.
private struct IntegrationsActivitySwitcherPlacement<Switcher: View>: ViewModifier {
    let switcher: Switcher

    func body(content: Content) -> some View {
        if #available(macOS 14.0, *) {
            content.toolbar {
                ToolbarItem(placement: .principal) { switcher }
            }
        } else {
            VStack(spacing: 0) {
                switcher
                    .fixedSize()
                    .padding(.vertical, 8)
                content
            }
        }
    }
}
