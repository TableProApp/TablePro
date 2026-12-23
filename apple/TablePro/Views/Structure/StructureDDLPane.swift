//
//  StructureDDLPane.swift
//  TablePro
//

import SwiftUI

// The table's CREATE statement as the database reports it, read-only, with no bar of its own (CC-8): Edit > Copy,
// File > Save As and File > Open in New Query Tab take it elsewhere, View > Zoom sizes it.
struct StructureDDLPane: View {
    let ddl: String
    let tableName: String
    let databaseType: DatabaseType
    let failure: String?
    let isLoading: Bool
    let onRetry: () -> Void

    var body: some View {
        content
            .showsCode(ddl.isEmpty ? nil : ShownCode(
                text: ddl,
                fileName: "\(tableName).sql",
                queryTabTitle: String(format: String(localized: "%@ DDL"), tableName)
            ))
    }

    @ViewBuilder
    private var content: some View {
        if let failure, ddl.isEmpty {
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the DDL"),
                message: failure,
                primary: PaneAction(String(localized: "Try Again"), identifier: "structure-ddl-retry") { onRetry() }
            )))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .valueStandInBackground()
        } else if ddl.isEmpty {
            StructureDDLStandIn(isLoading: isLoading)
        } else {
            VStack(spacing: 0) {
                if let failure {
                    DefinitionReloadNotice(reason: failure) { onRetry() }
                }
                CodeViewer(ddl, databaseType: databaseType, layout: .source, accessibilityIdentifier: "structure-ddl")
            }
        }
    }
}

// Where the statement would be, on the editor's background.
struct StructureDDLStandIn: View {
    var isLoading = false

    var body: some View {
        StatePane(state)
            .valueStandInBackground()
    }

    var state: PaneState {
        guard !isLoading else {
            return .loading(PaneState.Loading(title: String(localized: "Loading DDL")))
        }
        return .empty(PaneState.Empty(
            title: String(localized: "No DDL Available"),
            message: String(localized: "The database returned no definition for this object."),
            systemImage: "doc.plaintext"
        ))
    }
}
