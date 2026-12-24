//
//  CreateTableFormPreview.swift
//  TablePro
//

import SwiftUI

internal struct CreateTableFormPreview: View {
    internal let preview: CreateTableFormState.Preview
    internal let databaseType: DatabaseType

    internal var body: some View {
        Group {
            switch preview {
            case .statements(let text):
                CodeViewer(text, databaseType: databaseType, layout: .source, accessibilityIdentifier: "create-table-sql")
            case .message(let message):
                CreateTableSQLPreviewStandIn(content: .message(message))
            case .failed(let message):
                CreateTableSQLPreviewStandIn(content: .failed(message))
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("create-table-form-preview")
    }
}
