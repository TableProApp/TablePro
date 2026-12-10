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
    // A dump line is a fixed count of monospaced characters, so the popover is only as wide as
    // that count in the value font. Fixing the width instead wraps every line and breaks the
    // column alignment the dump exists for.
    static var popoverWidth: CGFloat {
        let line = ThemeEngine.shared.dataGridFonts.monoCharWidth
            * CGFloat(HexDumpLayout.lineWidthInCharacters)
        return line + textViewChromeWidth
    }

    // The text container's own inset on both edges, the layout manager's line fragment padding,
    // and room for the vertical scroller.
    private static let textViewChromeWidth: CGFloat = 42
}

// A binary value shown once: as hex bytes to edit where the cell can take them, as the dump (offset, bytes, text)
// where it cannot. The popover's heading carries the byte count and its footer the reason Done is off.
struct HexEditorBody: View {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let isEditable: Bool
    let onDraftChange: ((String) -> Void)?

    @State private var editableHex: String
    private let dumpText: String

    // `draft` reopens the editor on text typed before a switch to the dump, rather than on the stored value.
    init(initialValue: String?, isEditable: Bool = true, draft: String? = nil, onDraftChange: ((String) -> Void)? = nil) {
        self.isEditable = isEditable
        self.onDraftChange = onDraftChange
        let service = BlobFormattingService.shared
        let value = initialValue ?? ""
        self._editableHex = State(initialValue: draft ?? (value.isEmpty ? "" : (service.format(value, for: .edit) ?? "")))
        self.dumpText = value.isEmpty ? "" : (service.format(value, for: .detail) ?? "")
    }

    var body: some View {
        Group {
            if isEditable {
                HexInputTextView(text: $editableHex, font: themeEngine.valueFont)
                    .accessibilityIdentifier("hex-editor-bytes")
            } else {
                HexDumpDisplayView(text: dumpText, font: themeEngine.valueFont)
                    .accessibilityIdentifier("hex-editor-dump")
            }
        }
        .onChange(of: editableHex) { onDraftChange?($0) }
    }

    // "39 bytes" for the heading; nil while the hex does not parse.
    static func byteCount(ofHex hex: String) -> Int? {
        if hex.allSatisfy(\.isWhitespace) { return 0 }
        guard !hex.hasSuffix("…"), let raw = BlobFormattingService.shared.parseHex(hex) else { return nil }
        return raw.data(using: .isoLatin1)?.count
    }

    static func byteCountText(_ count: Int) -> String {
        count.formatted(.byteCount(style: .memory))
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
