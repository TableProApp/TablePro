//
//  QueryEditorPaneLayoutTests.swift
//  TableProTests
//
//  The query split stops its editor pane at a fixed minimum. What sits above and below the editor has to fit inside it,
//  or the editor's text runs over it.
//

import AppKit
import SwiftUI
import TableProEditorKit
import Testing

@testable import TablePro

@MainActor
enum QueryEditorPaneFixture {
    static func input(
        text: Binding<String> = .constant("SELECT 1"),
        footer: AnyView? = nil
    ) -> QueryEditorPaneInput {
        QueryEditorPaneInput(
            header: nil,
            footer: footer,
            editor: SQLEditorInput(
                text: text,
                cursorPositions: .constant([]),
                databaseType: .sqlite
            )
        )
    }
}

@MainActor
struct QueryEditorPaneLayoutTests {
    private func layOut(_ pane: QueryEditorPaneController, height: CGFloat) {
        pane.view.frame = NSRect(x: 0, y: 0, width: 900, height: height)
        pane.view.layoutSubtreeIfNeeded()
    }

    @Test("With nothing above or below it, the editor starts at the pane's top edge")
    func editorStartsAtTheTop() {
        let paneMinimum = CollapsibleSplitController.defaultTopMinimumThickness
        let pane = QueryEditorPaneController(input: QueryEditorPaneFixture.input())
        defer { pane.teardown() }
        layOut(pane, height: paneMinimum)

        let editor = pane.editor.textViewController.view.frame
        #expect(pane.header.frame.height == 0)
        if AppSettingsManager.shared.editor.keyBindings != .vim {
            #expect(pane.footer.frame.height == 0)
        }
        #expect(abs(editor.maxY - paneMinimum) < 0.5)
        #expect(editor.height > 0)
    }

    @Test("The parameters pane sits under the editor at its own height, inside the pane's minimum")
    func parametersPaneSitsUnderTheEditor() {
        let paneMinimum = CollapsibleSplitController.defaultTopMinimumThickness
        let parameters = AnyView(QueryParameterPanelView(
            parameters: .constant([QueryParameter(name: "id")]),
            onDismiss: {}
        ))
        let pane = QueryEditorPaneController(input: QueryEditorPaneFixture.input(footer: parameters))
        defer { pane.teardown() }
        layOut(pane, height: paneMinimum)

        let footer = pane.footer.frame
        let editor = pane.editor.textViewController.view.frame
        #expect(footer.height == pane.footer.intrinsicContentSize.height)
        #expect(footer.height > 0)
        #expect(footer.minY == 0)
        #expect(editor.minY >= footer.maxY - 0.5)
        #expect(editor.height > 0)
    }
}
