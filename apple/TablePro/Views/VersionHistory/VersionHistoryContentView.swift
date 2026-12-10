//
//  VersionHistoryContentView.swift
//  TablePro
//

import SwiftUI

internal struct VersionHistoryContentView: View {
    let content: String
    let databaseType: DatabaseType
    let exportFileName: String

    var body: some View {
        CodeViewer(content, databaseType: databaseType, layout: .source, accessibilityIdentifier: "version-history-content")
            .showsCode(ShownCode(
                text: content,
                fileName: exportFileName,
                queryTabTitle: (exportFileName as NSString).deletingPathExtension
            ))
    }
}
