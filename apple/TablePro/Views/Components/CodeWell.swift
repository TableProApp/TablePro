//
//  CodeWell.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProTheme

// Read-only code or a stored value, wrapped: a sideways scroll with no indicator cut the statement an approval runs.
internal struct CodeWell: View {
    private let text: String
    private let textStyle: NSFont.TextStyle

    @ObservedObject private var themeEngine = ThemeEngine.shared

    private static let shape = RoundedRectangle(cornerRadius: 6)

    internal init(_ text: String, textStyle: NSFont.TextStyle) {
        self.text = text
        self.textStyle = textStyle
    }

    internal var body: some View {
        Text(verbatim: text)
            .font(Self.font(textStyle, in: themeEngine.editorFonts))
            .themeForeground(.editorText, native: .primary)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor), in: Self.shape)
            .overlay(Self.shape.stroke(Color(nsColor: .separatorColor), lineWidth: 1))
    }

    internal static func font(_ textStyle: NSFont.TextStyle, in fonts: EditorFontCache) -> Font {
        Font(fonts.font(for: textStyle))
    }
}
