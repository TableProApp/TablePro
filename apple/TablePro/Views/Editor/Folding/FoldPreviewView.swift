//
//  FoldPreviewView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProEditorKit
import TableProGrammars

// The block behind a collapsed fold, shown while the pointer rests on its placeholder. A read-only editor draws it,
// since a collapsed fold is never laid out and so carries no highlighting to read back. The system popover draws the
// edge and the shadow; the editor's theme background keeps the code legible inside it.
struct FoldPreviewView: View {
    let layout: FoldPreviewMetrics.Layout
    let language: CodeLanguage

    @State private var text: String
    @State private var editorState = SourceEditorState()
    @State private var configuration = makeConfiguration()

    init(layout: FoldPreviewMetrics.Layout, language: CodeLanguage) {
        self.layout = layout
        self.language = language
        _text = State(initialValue: layout.text)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            SourceEditor(
                $text,
                language: language,
                configuration: configuration,
                state: $editorState
            )
            .frame(width: layout.size.width, height: layout.size.height)
            .onReceive(AppEvents.shared.themeChanged) { _ in
                configuration = Self.makeConfiguration()
            }

            if layout.hiddenLineCount > 0 {
                Divider()

                Text(layout.hiddenLineCount == 1
                    ? String(localized: "1 more line")
                    : String(format: String(localized: "%d more lines"), layout.hiddenLineCount))
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .padding(.horizontal, 10)
                    .padding(.vertical, 5)
            }
        }
    }

    private static func makeConfiguration() -> SourceEditorConfiguration {
        SourceEditorConfiguration(
            appearance: .init(
                theme: ThemeEngine.shared.makeEditorTheme(),
                font: ThemeEngine.shared.editorFonts.font,
                wrapLines: false
            ),
            behavior: .init(
                isEditable: false,
                isSelectable: false
            ),
            layout: .init(
                contentInsets: NSEdgeInsets(top: 8, left: 10, bottom: 8, right: 10)
            ),
            peripherals: EditorPeripherals.inline(lineNumbers: false, folding: false)
        )
    }
}
