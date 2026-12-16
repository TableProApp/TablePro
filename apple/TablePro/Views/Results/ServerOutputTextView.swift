//
//  ServerOutputTextView.swift
//  TablePro
//

import AppKit
import SwiftUI

/// A read-only text view that holds thousands of lines of server output without laying them out as SwiftUI text.
struct ServerOutputTextView: NSViewRepresentable {
    let text: String
    @ObservedObject private var themeEngine = ThemeEngine.shared

    func makeNSView(context: Context) -> NSScrollView {
        let scrollView = NSTextView.scrollableTextView()
        guard let textView = scrollView.documentView as? NSTextView else { return scrollView }
        textView.isEditable = false
        textView.isSelectable = true
        textView.isRichText = false
        textView.font = font
        textView.textColor = .labelColor
        textView.backgroundColor = .textBackgroundColor
        textView.textContainerInset = NSSize(width: 8, height: 8)
        context.coordinator.themeStyle = ThemeTextViewStyle(
            textView: textView,
            natives: ThemeTextViewStyle.Natives(of: textView)
        )
        textView.setAccessibilityLabel(String(localized: "Server output"))
        textView.setAccessibilityIdentifier("server-output-text")
        textView.string = text
        return scrollView
    }

    func updateNSView(_ scrollView: NSScrollView, context: Context) {
        guard let textView = scrollView.documentView as? NSTextView else { return }
        let font = font
        if textView.font != font {
            textView.font = font
        }
        if textView.string != text {
            textView.string = text
        }
    }

    private var font: NSFont {
        themeEngine.editorFonts.font(ofSize: NSFont.systemFontSize)
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    @MainActor
    final class Coordinator {
        var themeStyle: ThemeTextViewStyle?
    }
}
