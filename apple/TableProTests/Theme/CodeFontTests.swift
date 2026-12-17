//
//  CodeFontTests.swift
//  TableProTests
//
//  Code that wears the editor's colors draws the Editor font's family at the size its own surface keeps (#5057).
//  Both settings ship as System Mono, so a view that ignores the family looks right until a user picks another.
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProEditorKit
import Testing

/// Swaps the fonts on the shared `ThemeEngine`; the bodies are synchronous and `@MainActor`, so no suite running
/// in parallel sees them (`ValueFontTests`).
@Suite("Code font", .serialized)
@MainActor
struct CodeFontTests {
    private static let typography = TypographySettings(
        editorFontFamily: "Menlo",
        editorFontSize: 18,
        dataGridFontFamily: "Courier",
        dataGridFontSize: 11
    )

    private func withEditorFont(_ body: () throws -> Void) rethrows {
        let previous = AppSettingsManager.shared.typography
        ThemeEngine.shared.apply(typography: Self.typography)
        defer { ThemeEngine.shared.apply(typography: previous) }
        try body()
    }

    @Test("A size of the caller's own keeps the editor family")
    func fontOfSize() {
        withEditorFont {
            let font = ThemeEngine.shared.editorFonts.font(ofSize: 11)
            #expect(font.familyName == "Menlo")
            #expect(font.pointSize == 11)
        }
    }

    @Test("A text style's size keeps the editor family")
    func fontForTextStyle() {
        withEditorFont {
            let font = ThemeEngine.shared.editorFonts.font(for: .caption1)
            #expect(font.familyName == "Menlo")
            #expect(font.pointSize == NSFont.preferredFont(forTextStyle: .caption1).pointSize)
        }
    }

    @Test("System Mono stays the system monospaced font at a caller's size")
    func systemMonoAtAnySize() {
        let font = EditorFontCache(from: .default).font(ofSize: 15)
        #expect(font.familyName == NSFont.monospacedSystemFont(ofSize: 15, weight: .regular).familyName)
    }

    @Test("The source viewer draws the editor family at its own zoom size")
    func sourceViewer() {
        withEditorFont {
            let font = DDLTextView.makeConfiguration(fontSize: 16).appearance.font
            #expect(font.familyName == "Menlo")
            #expect(font.pointSize == 16)
        }
    }

    @Test("The trigger editor draws the editor family at the stored code size")
    func triggerEditor() throws {
        let zoomed = try EphemeralDefaults()
        zoomed.defaults.set(17.0, forKey: TriggerEditorView.fontSizeKey)

        withEditorFont {
            let font = TriggerEditorView.initialConfiguration(in: zoomed.defaults).appearance.font
            #expect(font.familyName == "Menlo")
            #expect(font.pointSize == 17)
        }
    }

    @Test("Server output draws the editor family")
    func serverOutput() throws {
        try withEditorFont {
            let window = ThemeTestFixture.host(ServerOutputTextView(text: "NOTICE: done"), size: NSSize(width: 480, height: 200))
            let textView = try #require(ThemeTestFixture.textViews(in: window).first)
            #expect(textView.font?.familyName == "Menlo")
            withExtendedLifetime(window) {}
        }
    }
}
