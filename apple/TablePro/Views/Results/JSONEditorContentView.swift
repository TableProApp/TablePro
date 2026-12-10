//
//  JSONEditorContentView.swift
//  TablePro
//

import SwiftUI

// The grid's JSON popover. Its draft lives in the session, so a click outside stages it and only Cancel drops it.
struct JSONEditorContentView: View {
    @ObservedObject var session: ValueEditSession
    let columnName: String?
    let onDismiss: () -> Void
    var onPopOut: ((String) -> Void)?

    private let openingText: String

    init(
        session: ValueEditSession,
        columnName: String? = nil,
        onDismiss: @escaping () -> Void,
        onPopOut: ((String) -> Void)? = nil
    ) {
        self.session = session
        self.columnName = columnName
        self.onDismiss = onDismiss
        self.onPopOut = onPopOut
        self.openingText = session.draft
    }

    var body: some View {
        JSONViewerView(
            text: .constant(openingText),
            isEditable: true,
            onDismiss: {
                session.cancel()
                onDismiss()
            },
            onCommit: { text in
                session.draft = text
                session.commit()
            },
            onPopOut: onPopOut,
            onDraftChange: { session.draft = $0 },
            footerNotice: session.refusedClose
                ? String(localized: "Not valid JSON. Fix it, or press Cancel to drop the change.")
                : nil
        )
        .frame(width: 560)
        .frame(minHeight: 200, maxHeight: 480)
    }
}
