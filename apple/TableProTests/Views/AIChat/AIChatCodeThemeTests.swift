//
//  AIChatCodeThemeTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProTheme
import Testing

@MainActor
struct AIChatCodeThemeTests {
    private static let json = "{\n  \"database\" : \"app\",\n  \"query\" : \"select * from users\"\n}"

    // The wells take the editor font's family, so under the default System Mono they draw what they drew before.
    @Test("The tool wells draw their former font under System Mono", arguments: [ColorScheme.light, .dark])
    func toolWellFontsMatchTheirFormerText(colorScheme: ColorScheme) throws {
        let former = try ThemeTestFixture.bitmap(
            of: Text(Self.json).font(.caption).fontDesign(.monospaced),
            colorScheme: colorScheme
        )
        let summary = try ThemeTestFixture.bitmap(
            of: Text(Self.json).font(AIChatToolUseBlockView.inputFont),
            colorScheme: colorScheme
        )
        let systemMono = EditorFontCache(from: .default)
        let input = try ThemeTestFixture.bitmap(
            of: Text(Self.json).font(CodeWell.font(AIChatToolUseBlockView.inputTextStyle, in: systemMono)),
            colorScheme: colorScheme
        )
        let result = try ThemeTestFixture.bitmap(
            of: Text(Self.json).font(CodeWell.font(AIChatToolResultBlockView.contentTextStyle, in: systemMono)),
            colorScheme: colorScheme
        )

        #expect(ThemeTestFixture.sameBytes(former, summary))
        #expect(ThemeTestFixture.sameBytes(former, input))
        #expect(ThemeTestFixture.sameBytes(former, result))
    }

    // The preview's scroll view renders empty offscreen, so the cell is drawn alone.
    @Test("A result preview cell wears the grid's text while the theme sets it")
    func resultPreviewFollowsTheGridText() throws {
        let pair = try ThemeTestFixture.pair([.gridText: "#FF00FF"])
        let preview = AIChatQueryResultView.Cell(value: "ada@example.com")
        try ThemeTestFixture.adopting(pair, appearance: .dark) {
            let row = try ThemeTestFixture.bitmap(of: preview, colorScheme: .dark)
            #expect(ThemeTestFixture.count(in: row, where: ThemeTestFixture.isMagenta) > 0)
        }
        try ThemeTestFixture.adopting(.builtIn, appearance: .dark) {
            let row = try ThemeTestFixture.bitmap(of: preview, colorScheme: .dark)
            #expect(ThemeTestFixture.count(in: row, where: ThemeTestFixture.isMagenta) == 0)
        }
    }
}
