//
//  EditorAreaControllerTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
import TableProEditorKit
import TableProTextEngine
import Testing

@testable import TablePro

@MainActor
struct EditorAreaControllerTests {
    private final class Flags {
        var resultsCollapsed = false
    }

    private func input(_ content: EditorAreaContent, flags: Flags) -> EditorAreaInput {
        EditorAreaInput(content: content)
    }

    private func query(_ flags: Flags, text: String = "SELECT 1") -> EditorAreaContent {
        .query(QueryTabInput(
            pane: QueryEditorPaneFixture.input(text: .constant(text)),
            results: AnyView(Text("Results")),
            isResultsCollapsed: Binding(get: { flags.resultsCollapsed }, set: { flags.resultsCollapsed = $0 }),
            resultsAutosaveName: "EditorAreaControllerTests.results"
        ))
    }

    private func tableTab() -> EditorAreaContent {
        .tableTab(TableTabInput(
            contentToken: TableTabContentToken(
                tabId: UUID(),
                content: .grid,
                gridPresentation: nil,
                standsInForGrid: false
            ),
            featureTip: nil,
            resultSetBar: nil,
            errorBanner: nil,
            outdatedNotice: nil,
            filterChrome: nil,
            content: AnyView(Color.clear),
            statusBar: AnyView(Text("status"))
        ))
    }

    private func editors(in view: NSView) -> [TextView] {
        var found: [TextView] = []
        if let textView = view as? TextView { found.append(textView) }
        for subview in view.subviews { found += editors(in: subview) }
        return found
    }

    @Test("Another kind of tab takes the editor down, and the next query tab gets a new one with its own text")
    func anotherTabTakesTheEditorDown() throws {
        let flags = Flags()
        let area = EditorAreaController(input: input(query(flags), flags: flags))
        defer { area.teardown() }
        let root = area.root.view
        root.frame = NSRect(x: 0, y: 0, width: 900, height: 700)
        root.layoutSubtreeIfNeeded()
        let editor = try #require(editors(in: root).first)

        area.apply(input(.view(AnyView(Text("Table"))), flags: flags))
        root.layoutSubtreeIfNeeded()
        #expect(editors(in: root).isEmpty)

        area.apply(input(query(flags, text: "SELECT 2"), flags: flags))
        root.layoutSubtreeIfNeeded()
        let next = try #require(editors(in: root).first)
        #expect(next !== editor)
        #expect(next.string == "SELECT 2")
    }

    @Test("A query tab switch keeps the editor and hands it the new tab's text")
    func queryTabSwitchKeepsTheEditor() throws {
        let flags = Flags()
        let area = EditorAreaController(input: input(query(flags), flags: flags))
        defer { area.teardown() }
        let root = area.root.view
        root.frame = NSRect(x: 0, y: 0, width: 900, height: 700)
        root.layoutSubtreeIfNeeded()
        let editor = try #require(editors(in: root).first)

        area.apply(input(query(flags, text: "SELECT 2"), flags: flags))
        root.layoutSubtreeIfNeeded()
        #expect(editors(in: root).first === editor)
        #expect(editor.string == "SELECT 2")
    }

    @Test("A table tab is held across table switches and released when another tab kind shows")
    func tableTabReleasedOnSwitch() {
        let flags = Flags()
        let area = EditorAreaController(input: input(tableTab(), flags: flags))
        defer { area.teardown() }
        let controller = area.tableTab
        #expect(controller != nil)

        // A second table tab reuses the one controller.
        area.apply(input(tableTab(), flags: flags))
        #expect(area.tableTab === controller)

        // A query tab releases it, so the shown table's rows and its grid's summary ownership are freed.
        area.apply(input(query(flags), flags: flags))
        #expect(area.tableTab == nil)

        // A table tab after an interlude is a fresh controller, as before #4528.
        area.apply(input(tableTab(), flags: flags))
        #expect(area.tableTab != nil)
        #expect(area.tableTab !== controller)

        // Another tab kind releases it too.
        area.apply(input(.view(AnyView(Text("other"))), flags: flags))
        #expect(area.tableTab == nil)
    }
}
