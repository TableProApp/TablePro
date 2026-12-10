//
//  HexEditorContentView.swift
//  TablePro
//
//  The hex dump and editor a binary cell's popover shows, unframed so a viewer that puts it
//  behind a tab sizes the popover once.
//

import AppKit
import SwiftUI

@MainActor
internal enum HexEditorMetrics {
    /// A dump line is a fixed count of monospaced characters, so the popover is only as wide as
    /// that count in the value font. Fixing the width instead wraps every line and breaks the
    /// column alignment the dump exists for.
    static var popoverWidth: CGFloat {
        let line = ThemeEngine.shared.dataGridFonts.monoCharWidth
            * CGFloat(HexDumpLayout.lineWidthInCharacters)
        return line + textViewChromeWidth
    }

    /// The text container's own inset on both edges, the layout manager's line fragment padding,
    /// and room for the vertical scroller.
    private static let textViewChromeWidth: CGFloat = 42
}

struct HexEditorBody: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let initialValue: String?
    let isEditable: Bool
    let onCommit: (String) -> Void
    let onCommitBytes: ((Data) -> Void)?
    let onDismiss: () -> Void
    let onDraftChange: ((String) -> Void)?

    @State private var hexDumpText: String
    @State private var editableHex: String
    @State private var isValid: Bool = true
    @State private var isTruncated: Bool = false
    @State private var byteCount: Int = 0
    @State private var validateTask: Task<Void, Never>?

    /// Whether the value this editor opened on was already a prefix. It is a fact about the stored
    /// value, so it is settled once here and never recomputed from what the user types. Deriving it
    /// from the draft instead let deleting the ellipsis re-enable Save over a value the editor only
    /// ever held the first 10,240 bytes of, which then overwrote the rest of the blob.
    private let sourceIsTruncated: Bool

    init(
        initialValue: String?,
        isEditable: Bool = true,
        onCommit: @escaping (String) -> Void = { _ in },
        onCommitBytes: ((Data) -> Void)? = nil,
        onDismiss: @escaping () -> Void,
        onDraftChange: ((String) -> Void)? = nil
    ) {
        self.initialValue = initialValue
        self.isEditable = isEditable
        self.onCommit = onCommit
        self.onCommitBytes = onCommitBytes
        self.onDismiss = onDismiss
        self.onDraftChange = onDraftChange

        let service = BlobFormattingService.shared
        if let value = initialValue, !value.isEmpty {
            let editHex = service.format(value, for: .edit) ?? ""
            let truncated = editHex.hasSuffix("…")
            self._hexDumpText = State(initialValue: service.format(value, for: .detail) ?? "")
            self._editableHex = State(initialValue: editHex)
            self._byteCount = State(initialValue: value.data(using: .isoLatin1)?.count ?? 0)
            self._isTruncated = State(initialValue: truncated)
            self._isValid = State(initialValue: !truncated)
            self.sourceIsTruncated = truncated
        } else {
            self._hexDumpText = State(initialValue: "")
            self._editableHex = State(initialValue: "")
            self._byteCount = State(initialValue: 0)
            self.sourceIsTruncated = false
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HexDumpDisplayView(text: hexDumpText, font: themeEngine.valueFont)

            if isEditable {
                Divider()

                VStack(alignment: .leading, spacing: 4) {
                    Text("Editable Hex")
                        .font(.caption)
                        .foregroundStyle(.secondary)

                    HexInputTextView(text: $editableHex, font: themeEngine.valueFont)
                        .frame(height: 80)

                    HStack(spacing: 4) {
                        Text("\(byteCount) bytes")
                            .font(.caption)
                            .foregroundStyle(.tertiary)

                        if sourceIsTruncated || isTruncated {
                            Text(String(localized: "Truncated, read only"))
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        } else if !isValid, !editableHex.isEmpty {
                            NoticeLabel(String(localized: "Invalid hex"), severity: .error)
                                .font(.caption)
                        }

                        Spacer()
                    }
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)

                Divider()

                HStack {
                    Spacer()
                    Button("Cancel") { onDismiss() }
                        .keyboardShortcut(.cancelAction)
                    Button("Save") { saveHex() }
                        .keyboardShortcut(.defaultAction)
                        .disabled(!isValid || isTruncated || sourceIsTruncated)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            } else {
                Divider()

                HStack(spacing: 4) {
                    Text("\(byteCount) bytes")
                        .font(.caption)
                        .foregroundStyle(.tertiary)
                    Spacer()
                    Button("Close") { onDismiss() }
                        .keyboardShortcut(.cancelAction)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
            }
        }
        .onChange(of: editableHex) { newValue in
            scheduleValidation(newValue)
            onDraftChange?(newValue)
        }
    }

    // MARK: - Actions

    private func saveHex() {
        guard isValid, !sourceIsTruncated else { return }

        if editableHex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            if initialValue != nil, initialValue != "" {
                if let onCommitBytes {
                    onCommitBytes(Data())
                } else {
                    onCommit("")
                }
            }
            onDismiss()
            return
        }

        guard let rawValue = BlobFormattingService.shared.parseHex(editableHex) else { return }
        if rawValue != initialValue {
            if let onCommitBytes, let data = rawValue.data(using: .isoLatin1) {
                onCommitBytes(data)
            } else {
                onCommit(rawValue)
            }
        }
        onDismiss()
    }

    private func scheduleValidation(_ hex: String) {
        validateTask?.cancel()
        validateTask = Task { @MainActor in
            do {
                try await Task.sleep(for: .milliseconds(100))
            } catch {
                return
            }
            validateHex(hex)
        }
    }

    private func validateHex(_ hex: String) {
        if hex.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            isValid = true
            isTruncated = false
            byteCount = 0
            hexDumpText = ""
            return
        }

        if hex.hasSuffix("…") {
            isTruncated = true
            isValid = false
            return
        }

        isTruncated = false
        if let parsed = BlobFormattingService.shared.parseHex(hex) {
            isValid = true
            byteCount = parsed.data(using: .isoLatin1)?.count ?? 0
            hexDumpText = parsed.formattedAsHexDump() ?? ""
        } else {
            isValid = false
            byteCount = 0
        }
    }
}

struct HexDumpDisplayView: NSViewRepresentable {
    let text: String
    let font: NSFont

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSTextView.scrollableTextView()
        guard let textView = scrollView.documentView as? NSTextView else {
            return scrollView
        }

        textView.isEditable = false
        textView.isSelectable = true
        textView.font = font
        textView.textContainerInset = NSSize(width: 8, height: 8)
        textView.backgroundColor = NSColor.textBackgroundColor
        textView.textColor = NSColor.secondaryLabelColor
        context.coordinator.themeStyle = ThemeTextViewStyle(
            textView: textView,
            natives: ThemeTextViewStyle.Natives(of: textView)
        )
        textView.string = text

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? NSTextView else { return }
        if textView.font != font {
            textView.font = font
        }
        if textView.string != text {
            textView.string = text
        }
    }

    @MainActor
    final class Coordinator {
        var themeStyle: ThemeTextViewStyle?
    }
}

private struct HexInputTextView: NSViewRepresentable {
    @Binding var text: String
    let font: NSFont

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSTextView.scrollableTextView()
        guard let textView = scrollView.documentView as? NSTextView else {
            return scrollView
        }

        textView.isEditable = true
        textView.isSelectable = true
        textView.font = font
        textView.textContainerInset = NSSize(width: 8, height: 8)
        textView.backgroundColor = NSColor.textBackgroundColor
        textView.textColor = NSColor.labelColor
        context.coordinator.themeStyle = ThemeTextViewStyle(
            textView: textView,
            natives: ThemeTextViewStyle.Natives(of: textView)
        )
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.isAutomaticTextReplacementEnabled = false
        textView.isAutomaticSpellingCorrectionEnabled = false
        textView.isGrammarCheckingEnabled = false
        textView.allowsUndo = true

        textView.textContainer?.widthTracksTextView = true
        textView.isHorizontallyResizable = false

        textView.delegate = context.coordinator
        textView.string = text

        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? NSTextView else { return }
        if textView.font != font {
            textView.font = font
        }
        if textView.string != text, !context.coordinator.isUpdating {
            textView.string = text
        }
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: HexInputTextView
        var isUpdating = false
        var themeStyle: ThemeTextViewStyle?

        init(_ parent: HexInputTextView) {
            self.parent = parent
        }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? NSTextView else { return }
            isUpdating = true
            parent.text = textView.string
            isUpdating = false
        }
    }
}
