//
//  CreateTableFormPreview.swift
//  TablePro
//

import SwiftUI

internal struct CreateTableFormPreview: View {
    internal let preview: CreateTableFormState.Preview
    internal let databaseType: DatabaseType

    @AppStorage(CodeTextSize.key, store: AppStorageEnvironment.shared.defaults) private var fontSize = CodeTextSize.defaultSize

    internal var body: some View {
        Group {
            switch preview {
            case .statements(let text):
                DDLTextView(ddl: text, fontSize: $fontSize, databaseType: databaseType)
            case .message(let message):
                VStack(spacing: 8) {
                    Image(systemName: "doc.plaintext")
                        .font(.largeTitle)
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                    Text(message)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                }
                .padding()
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .valueStandInBackground()
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("create-table-form-preview")
    }
}
