//
//  SourceFileDiskChangeBanner.swift
//  TablePro
//

import SwiftUI

internal struct SourceFileDiskChangeBanner: View {
    let fileName: String
    let change: SourceFileDiskChange
    let onReload: @MainActor () -> Void
    let onSaveAs: @MainActor () -> Void
    let onDismiss: () -> Void

    var body: some View {
        NoticeBar(
            severity: .warning,
            message: message,
            detail: detail,
            actions: [action],
            onDismiss: onDismiss
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("source-file-disk-change-banner")
    }

    internal var message: String {
        switch change {
        case .modified:
            return String(format: String(localized: "“%@” Changed on Disk"), fileName)
        case .missing:
            return String(format: String(localized: "“%@” Can't Be Found"), fileName)
        }
    }

    private var detail: String {
        switch change {
        case .modified:
            return String(localized: "Your edits are kept until you reload.")
        case .missing:
            return String(localized: "It may have been moved or deleted. Save a copy to keep your edits.")
        }
    }

    private var action: PaneAction {
        switch change {
        case .modified:
            return PaneAction(String(localized: "Reload"), identifier: "source-file-reload", perform: onReload)
        case .missing:
            return PaneAction(String(localized: "Save As…"), identifier: "source-file-save-as", perform: onSaveAs)
        }
    }
}
