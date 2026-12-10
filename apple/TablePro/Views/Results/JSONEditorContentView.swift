//
//  JSONEditorContentView.swift
//  TablePro
//

import SwiftUI

// The grid's JSON popover. Its draft lives in the session, so a click outside stages it and only Cancel drops it.
struct JSONEditorContentView: View {
    @ObservedObject var session: ValueEditSession
    let heading: PopoverEditorHeading
    let onDismiss: () -> Void
    var onOpenInWindow: ((String) -> Void)?

    private let openingText: String

    init(
        session: ValueEditSession,
        heading: PopoverEditorHeading,
        onDismiss: @escaping () -> Void,
        onOpenInWindow: ((String) -> Void)? = nil
    ) {
        self.session = session
        self.heading = heading
        self.onDismiss = onDismiss
        self.onOpenInWindow = onOpenInWindow
        self.openingText = session.draft
    }

    var body: some View {
        JSONViewerView(
            text: .constant(openingText),
            isEditable: true,
            chrome: .popover(heading, onOpenInWindow: onOpenInWindow),
            onDismiss: {
                session.cancel()
                onDismiss()
            },
            onCommit: { text in
                session.draft = text
                session.commit()
            },
            onDraftChange: { session.draft = $0 },
            footerNotice: session.refusedClose
                ? String(localized: "Not valid JSON. Fix it, or press Cancel to drop the change.")
                : nil
        )
        .frame(width: 560)
        .frame(minHeight: 240, idealHeight: 420, maxHeight: 520)
    }
}
