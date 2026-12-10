//
//  BlobPopoverContentView.swift
//  TablePro
//

import SwiftUI

// Bytes that read as an image get the drawing first, the hex one segment away; anything else is the hex alone. With
// no session the cell cannot take the value (a read-only column, or a value shown only in part), so it is a viewer.
internal struct BlobPopoverContentView: View {
    let initialValue: String?
    let image: CellImageValue?
    let heading: PopoverEditorHeading
    let session: ValueEditSession?
    let onDismiss: () -> Void
    var onOpenInWindow: (() -> Void)?

    @State private var mode: CellImageViewMode = .image
    @State private var showsDump = false
    @State private var draft: String

    init(
        initialValue: String?,
        image: CellImageValue?,
        heading: PopoverEditorHeading,
        session: ValueEditSession?,
        onDismiss: @escaping () -> Void,
        onOpenInWindow: (() -> Void)? = nil
    ) {
        self.initialValue = initialValue
        self.image = image
        self.heading = heading
        self.session = session
        self.onDismiss = onDismiss
        self.onOpenInWindow = onOpenInWindow
        self._draft = State(initialValue: session?.draft ?? "")
    }

    var body: some View {
        PopoverEditorShell(
            PopoverEditorHeading(column: heading.title, detail: detail),
            notice: notice,
            actions: actions,
            onOpenInWindow: image == nil ? nil : onOpenInWindow
        ) {
            if image != nil {
                CellImageViewer<EmptyView>.modePicker(mode: $mode, sourceKind: .hex)
            } else if session != nil {
                // The dump keeps offsets and the text column beside the bytes being edited, one segment away.
                Picker(String(localized: "View Mode"), selection: $showsDump) {
                    Text(String(localized: "Hex")).tag(false)
                    Text(String(localized: "Dump")).tag(true)
                }
                .viewSwitcherStyle()
                .labelsHidden()
                .fixedSize()
                .accessibilityIdentifier("hex-editor-mode")
            }
        } content: {
            if let image {
                CellImageViewer(
                    data: { image.data },
                    format: image.format,
                    sourceKind: .hex,
                    mode: $mode
                ) {
                    hexEditor
                }
            } else {
                hexEditor
            }
        }
        .frame(width: HexEditorMetrics.popoverWidth + 24)
        .frame(minHeight: 220, idealHeight: session == nil ? 320 : 380, maxHeight: 480)
    }

    @ViewBuilder
    private var hexEditor: some View {
        if showsDump, image == nil {
            HexDumpDisplayView(text: draftDump, font: ThemeEngine.shared.valueFont)
                .accessibilityIdentifier("hex-editor-dump")
        } else {
            HexEditorBody(initialValue: initialValue, isEditable: session != nil, draft: session == nil ? nil : draft) { hex in
                draft = hex
                session?.draft = hex
            }
        }
    }

    private var draftDump: String {
        guard let raw = BlobFormattingService.shared.parseHex(draft) else { return "" }
        return BlobFormattingService.shared.format(raw, for: .detail) ?? ""
    }

    // The type, then how many bytes the value holds now.
    private var detail: String? {
        let count = session == nil
            ? initialValue?.data(using: .isoLatin1)?.count
            : HexEditorBody.byteCount(ofHex: draft)
        let parts = [heading.detail, count.map(HexEditorBody.byteCountText)].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }

    private var notice: String? {
        guard session != nil, HexEditorBody.byteCount(ofHex: draft) == nil else { return nil }
        return String(localized: "Not valid hex. Fix it, or press Cancel to drop the change.")
    }

    private var actions: PopoverEditorActions? {
        guard let session else { return nil }
        return PopoverEditorActions(
            canDone: HexEditorBody.byteCount(ofHex: draft) != nil,
            onCancel: {
                session.cancel()
                onDismiss()
            },
            onDone: {
                session.draft = draft
                session.commit()
                onDismiss()
            }
        )
    }
}
