//
//  TrailingPaneCommandTitleTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct TrailingPaneCommandTitleTests {
    private struct Row {
        let stored: TrailingPaneSurface
        let isOpen: Bool
        let isAIEnabled: Bool
        let paneTitle: String
        let assistantTitle: String

        var context: TrailingPaneCommandResolver.Context {
            TrailingPaneCommandResolver.Context(
                storedSurface: stored,
                isPaneOpen: isOpen,
                isAIEnabled: isAIEnabled,
                hasContent: true
            )
        }

        var label: String {
            "stored=\(stored) open=\(isOpen) ai=\(isAIEnabled)"
        }
    }

    private static let showInspector = String(localized: "Show Inspector")
    private static let hideInspector = String(localized: "Hide Inspector")
    private static let showAssistant = String(localized: "Show Assistant")
    private static let hideAssistant = String(localized: "Hide Assistant")

    // Written out rather than derived, so the table is the specification and not a second copy of the resolver.
    private static let rows: [Row] = [
        Row(stored: .inspector, isOpen: true, isAIEnabled: true,
            paneTitle: hideInspector, assistantTitle: showAssistant),
        Row(stored: .inspector, isOpen: true, isAIEnabled: false,
            paneTitle: hideInspector, assistantTitle: showAssistant),
        Row(stored: .inspector, isOpen: false, isAIEnabled: true,
            paneTitle: showInspector, assistantTitle: showAssistant),
        Row(stored: .inspector, isOpen: false, isAIEnabled: false,
            paneTitle: showInspector, assistantTitle: showAssistant),
        Row(stored: .assistant, isOpen: true, isAIEnabled: true,
            paneTitle: showInspector, assistantTitle: hideAssistant),
        Row(stored: .assistant, isOpen: true, isAIEnabled: false,
            paneTitle: hideInspector, assistantTitle: showAssistant),
        Row(stored: .assistant, isOpen: false, isAIEnabled: true,
            paneTitle: showInspector, assistantTitle: showAssistant),
        Row(stored: .assistant, isOpen: false, isAIEnabled: false,
            paneTitle: showInspector, assistantTitle: showAssistant),
    ]

    @Test("The table covers every combination once")
    func tableIsComplete() {
        let labels = Set(Self.rows.map(\.label))
        #expect(labels.count == Self.rows.count)
        #expect(Self.rows.count == TrailingPaneSurface.allCases.count * 2 * 2)
    }

    @Test("View > Show Inspector names the column the pane toggle acts on")
    func paneToggleTitle() {
        for row in Self.rows {
            #expect(TrailingPaneCommandResolver.paneToggleTitle(row.context) == row.paneTitle, "\(row.label)")
        }
    }

    @Test("View > Show Assistant offers to hide only an assistant that is on screen")
    func assistantToggleTitle() {
        for row in Self.rows {
            #expect(
                TrailingPaneCommandResolver.assistantToggleTitle(row.context) == row.assistantTitle,
                "\(row.label)"
            )
        }
    }

    // A title that says Hide has to hide, and one that says Show has to open the pane on the surface it names.
    @Test("Each title matches what the command then does")
    func titlesMatchTheirEffects() {
        for row in Self.rows {
            let effect = TrailingPaneCommandResolver.paneToggle(row.context)
            #expect((effect == .hide) == (row.paneTitle == Self.hideInspector), "\(row.label)")
            if row.paneTitle == Self.showInspector {
                #expect(effect == .reveal(.inspector), "\(row.label)")
            }

            let assistant = TrailingPaneCommandResolver.assistantToggle(row.context)
            if row.assistantTitle == Self.hideAssistant {
                #expect(assistant == .hide, "\(row.label)")
            } else {
                #expect(assistant != .hide, "\(row.label)")
            }
        }
    }

    @Test("Each focus command reveals its own surface")
    func focusTargets() {
        let context = Self.context(stored: .inspector, isOpen: false)
        #expect(TrailingPaneCommandResolver.inspectorFocus(context) == .inspector)
        #expect(TrailingPaneCommandResolver.assistantFocus(context) == .assistant)
    }

    // Two commands over one pane read like two commands over two panes because each swaps to its own surface.
    @Test("Show Inspector over an open assistant swaps rather than closes")
    func inspectorOverAssistantSwaps() {
        let context = Self.context(stored: .assistant, isOpen: true)
        #expect(TrailingPaneCommandResolver.paneToggle(context) == .reveal(.inspector))
        #expect(TrailingPaneCommandResolver.assistantToggle(context) == .hide)
    }

    @Test("Show Assistant over an open inspector swaps rather than closes")
    func assistantOverInspectorSwaps() {
        let context = Self.context(stored: .inspector, isOpen: true)
        #expect(TrailingPaneCommandResolver.assistantToggle(context) == .reveal(.assistant))
        #expect(TrailingPaneCommandResolver.paneToggle(context) == .hide)
    }

    @Test("With AI off Show Assistant is dimmed")
    func aiOffDimsTheAssistant() {
        let context = Self.context(stored: .assistant, isOpen: false, isAIEnabled: false)
        #expect(TrailingPaneCommandResolver.assistantToggle(context) == nil)
        #expect(TrailingPaneCommandResolver.assistantFocus(context) == nil)
    }

    // Closing a pane the user left open must still work, or a dropped connection strands an empty column.
    @Test("Without content the pane can be closed but not opened")
    func withoutContentThePaneOnlyCloses() {
        let open = Self.context(stored: .inspector, isOpen: true, hasContent: false)
        let closed = Self.context(stored: .inspector, isOpen: false, hasContent: false)
        #expect(TrailingPaneCommandResolver.canTogglePane(open))
        #expect(!TrailingPaneCommandResolver.canTogglePane(closed))

        let assistantOpen = Self.context(stored: .assistant, isOpen: true, hasContent: false)
        let assistantClosed = Self.context(stored: .assistant, isOpen: false, hasContent: false)
        #expect(TrailingPaneCommandResolver.assistantToggle(assistantOpen) == .hide)
        #expect(TrailingPaneCommandResolver.assistantToggle(assistantClosed) == nil)
    }

    private static func context(
        stored: TrailingPaneSurface,
        isOpen: Bool,
        isAIEnabled: Bool = true,
        hasContent: Bool = true
    ) -> TrailingPaneCommandResolver.Context {
        TrailingPaneCommandResolver.Context(
            storedSurface: stored,
            isPaneOpen: isOpen,
            isAIEnabled: isAIEnabled,
            hasContent: hasContent
        )
    }
}
