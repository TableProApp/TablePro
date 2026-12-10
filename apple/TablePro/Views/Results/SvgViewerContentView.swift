//
//  SvgViewerContentView.swift
//  TablePro
//

import SwiftUI

/// The popover a text cell holding SVG markup opens: the drawing, with the markup one segment away
/// and still editable where the cell is. Sized by its content, inside the popover limits.
internal struct SvgViewerContentView: View {
    let heading: PopoverEditorHeading
    let session: ValueEditSession?
    let onDismiss: () -> Void
    var onOpenInWindow: ((String) -> Void)?

    @State private var text: String
    @State private var mode: CellImageViewMode = .image

    init(
        initialValue: String,
        heading: PopoverEditorHeading,
        session: ValueEditSession?,
        onDismiss: @escaping () -> Void,
        onOpenInWindow: ((String) -> Void)? = nil
    ) {
        self.heading = heading
        self.session = session
        self.onDismiss = onDismiss
        self.onOpenInWindow = onOpenInWindow
        self._text = State(initialValue: session?.draft ?? initialValue)
    }

    var body: some View {
        PopoverEditorShell(
            heading,
            actions: actions,
            onOpenInWindow: onOpenInWindow.map { open in { open(text) } }
        ) {
            CellImageViewer<EmptyView>.modePicker(mode: $mode, sourceKind: .markup)
        } content: {
            CellImageViewer(
                data: { Data(text.utf8) },
                format: .svg,
                sourceKind: .markup,
                mode: $mode
            ) {
                ValueSourceEditor(text: $text, isEditable: session != nil)
            }
        }
        .frame(minWidth: 360, idealWidth: 480, maxWidth: 640, minHeight: 260, idealHeight: 360, maxHeight: 520)
        .onChange(of: text) { edited in session?.draft = edited }
    }

    private var actions: PopoverEditorActions? {
        guard let session else { return nil }
        return PopoverEditorActions(
            onCancel: {
                session.cancel()
                onDismiss()
            },
            onDone: {
                session.draft = text
                session.commit()
                onDismiss()
            }
        )
    }
}
