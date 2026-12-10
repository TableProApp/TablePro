//
//  ConnectionEditorPaneView.swift
//  TablePro
//

import SwiftUI

// One Form per tab, so a pane scrolls as one page; each facet view adds its own sections to it.
struct ConnectionEditorPaneView: View {
    @ObservedObject var store: ConnectionEditorStore
    let pane: ConnectionEditorPane

    var body: some View {
        if pane == .general {
            form.modifier(GeneralFacetBehavior(store: store))
        } else {
            form
        }
    }

    private var form: some View {
        Form {
            ForEach(store.layout.facets(in: pane)) { facet in
                ConnectionEditorFacetSections(store: store, facet: facet.facet)
            }
        }
        .formStyle(.grouped)
        .scrollsToEditorFocus(pane, store: store)
    }
}

struct ConnectionEditorFacetSections: View {
    let store: ConnectionEditorStore
    let facet: ConnectionFacet

    var body: some View {
        switch facet {
        case .general: GeneralFacetView(store: store)
        case .sshAndProxies: SSHAndProxiesFacetView(store: store)
        case .sslTLS: SSLFacetView(store: store)
        case .appearance: AppearanceFacetView(store: store)
        case .safeMode: SafeModeFacetView(store: store)
        case .aiAndMCP: AIAndMCPFacetView(store: store)
        case .startup: StartupFacetView(store: store)
        case .advanced: AdvancedFacetView(store: store)
        }
    }
}
