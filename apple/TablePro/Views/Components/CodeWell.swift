//
//  CodeWell.swift
//  TablePro
//

import SwiftUI
import TableProTheme

// Read-only code or a stored value, wrapped: a sideways scroll with no indicator cut the statement an approval runs.
internal struct CodeWell: View {
    private let text: String
    private let font: Font

    private static let shape = RoundedRectangle(cornerRadius: 6)

    internal init(_ text: String, font: Font) {
        self.text = text
        self.font = font
    }

    internal var body: some View {
        Text(verbatim: text)
            .font(font)
            .themeForeground(.editorText, native: .primary)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor), in: Self.shape)
            .overlay(Self.shape.stroke(Color(nsColor: .separatorColor), lineWidth: 1))
    }
}
