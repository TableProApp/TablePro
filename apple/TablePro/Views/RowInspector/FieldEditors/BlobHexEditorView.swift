import SwiftUI
import TableProTheme

internal struct BlobHexEditorView: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let context: FieldEditorContext
    /// False inside a pane that is already a value well, the image field's source pane.
    var drawsWell = true

    @FocusState private var isFocused: Bool
    @State private var hexEditText = ""

    /// The editable form stops at 10,240 bytes and marks the cut with a trailing ellipsis, so what
    /// the field holds is a prefix rather than the value. Committing it would write that prefix over
    /// the whole column: measured, a 50,000-byte value came back as 10,240, losing 39,760 bytes with
    /// the save reporting success. The pop-out editor has always refused this; the inline one read
    /// the same marker as a syntax error, so it reported "Invalid hex" over an untouched value and
    /// then silently reverted every edit on blur.
    ///
    /// Recorded from the stored value when the draft is loaded, never asked of `hexEditText`, which
    /// is the user's to type into: reading the marker off the draft let an ordinary blob well under
    /// the limit be locked for good by pasting an ellipsis into it. It is cached rather than
    /// computed per read because the formatter materializes the whole backing string before it
    /// takes its 10,240-byte prefix, and a computed property pays that on every body pass, twice.
    @State private var isTruncated = false

    /// The stored value the draft was formatted from. A connection switch or a trailing-pane swap
    /// re-adds the editor with the draft intact, and reloading there overwrote typing not yet
    /// committed. A first-appearance flag would not do: this branch is rebuilt when the field leaves
    /// read-only (a row marked deleted, then restored), and its new `onChange` misses what changed.
    @State private var draftSource: String?
    // Another document reloads the draft even while the field has focus.
    @State private var draftDocument: UUID?

    var body: some View {
        if context.isReadOnly {
            readOnlyHexView
        } else {
            editableHexView
        }
    }

    /// A dump line is wider than the inspector at any font, so it scrolls in both axes. Letting it
    /// wrap to the pane instead folds each line onto the next and the offset, hex and ASCII columns
    /// stop lining up, which is the whole point of a dump.
    ///
    /// It names the value font rather than inheriting one for the same reason. The row supplies that
    /// font only for `.blobHex`; reached through `.image`, which opts out of the value-font domain,
    /// this identical view drew in the proportional system face and its columns stopped lining up.
    private var readOnlyHexView: some View {
        ScrollView([.horizontal, .vertical]) {
            Text(BlobFormattingService.shared.format(context.value.wrappedValue, for: .detail) ?? "")
                .font(themeEngine.valueFontSwiftUI)
                .themeForeground(.editorText, native: .primary)
                .textSelection(.enabled)
                .fixedSize()
                .frame(maxWidth: .infinity, alignment: .topLeading)
        }
        .frame(maxHeight: 120)
        .modifier(DumpWell(isEnabled: drawsWell))
    }

    /// A value past the cap shows the dump it can show, selectable, rather than a disabled field.
    /// A disabled `TextField` on macOS cannot take first responder or have its text selected, so
    /// gating the editor that way took the value away from the keyboard and the pasteboard both,
    /// while `InspectorFieldListView.moveFocus` went on stopping at the row.
    private var editableHexView: some View {
        VStack(alignment: .leading, spacing: 2) {
            if isTruncated {
                readOnlyHexView
            } else {
                ValueTextField(
                    text: $hexEditText,
                    placeholder: String(localized: "Hex bytes"),
                    font: themeEngine.valueFont,
                    lineLimit: 3...8
                )
                    .modifier(FieldWell(isEnabled: drawsWell))
                    .focused($isFocused)
                    .onChange(of: isFocused) { _ in
                        if !isFocused {
                            commitHexEdit()
                        }
                    }
            }

            statusLine
        }
        .onAppear(perform: loadDraftIfStale)
        // The argument, never `context`: an action reads the previous render's.
        .onChange(of: DraftSource(documentID: context.documentID, stored: context.value.wrappedValue)) { source in
            if source.documentID != draftDocument || !isFocused {
                loadDraft(from: source)
            }
        }
    }

    private var statusLine: some View {
        HStack(spacing: 4) {
            if let byteCount = context.value.wrappedValue.data(using: .isoLatin1)?.count, byteCount > 0 {
                Text("\(byteCount) bytes")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }

            if isTruncated {
                Text("Truncated, read only")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            } else if BlobFormattingService.shared.parseHex(hexEditText) == nil, !hexEditText.isEmpty {
                NoticeLabel(String(localized: "Invalid hex"), severity: .error)
                    .font(.caption2)
            }
        }
    }

    /// One place that formats the stored value for editing, so the draft and the truncation flag
    /// are always taken from the same read rather than from two.
    private struct DraftSource: Equatable {
        let documentID: UUID?
        let stored: String
    }

    private func loadDraft() {
        loadDraft(from: DraftSource(documentID: context.documentID, stored: context.value.wrappedValue))
    }

    private func loadDraft(from source: DraftSource) {
        let formatted = BlobFormattingService.shared.format(source.stored, for: .edit) ?? ""
        hexEditText = formatted
        isTruncated = formatted.hasSuffix("…")
        draftSource = source.stored
        draftDocument = source.documentID
    }

    private func loadDraftIfStale() {
        guard draftSource != context.value.wrappedValue || draftDocument != context.documentID else { return }
        loadDraft()
    }

    private func commitHexEdit() {
        guard !isTruncated else { return }
        guard let raw = BlobFormattingService.shared.parseHex(hexEditText) else {
            loadDraft()
            return
        }
        // The bytes the field already holds stage nothing, so leaving it untouched never marks the row edited.
        guard !(raw as NSString).isEqual(to: context.value.wrappedValue) else { return }
        if let commitBytes = context.commitBytes,
           let data = raw.data(using: .isoLatin1) {
            commitBytes(data)
        } else {
            context.value.wrappedValue = raw
        }
    }
}

/// The well every other value sits in, except inside a pane that is already one.
private struct DumpWell: ViewModifier {
    let isEnabled: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if isEnabled {
            content
                .valueWellPadding()
                .valueWell()
        } else {
            content
        }
    }
}

/// The editable field draws its own text inset, so its well adds no padding.
private struct FieldWell: ViewModifier {
    let isEnabled: Bool

    @ViewBuilder
    func body(content: Content) -> some View {
        if isEnabled {
            content.valueWell()
        } else {
            content
        }
    }
}
