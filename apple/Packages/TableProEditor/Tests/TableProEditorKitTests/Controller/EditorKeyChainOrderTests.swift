//
//  EditorKeyChainOrderTests.swift
//  TableProEditorKitTests
//

import AppKit
import Carbon.HIToolbox
import SwiftUI
@testable import TableProEditorKit
import TableProTextEngine
import Testing

@MainActor
private final class ClaimingCoordinator: TextViewCoordinator {
    var claimedKeyCodes: Set<Int> = []
    private(set) var seenKeyCodes: [Int] = []

    func prepareCoordinator(controller: TextViewController) { }

    func textViewShouldClaimKeyDown(controller: TextViewController, event: NSEvent) -> NSEvent? {
        seenKeyCodes.append(Int(event.keyCode))
        return claimedKeyCodes.contains(Int(event.keyCode)) ? nil : event
    }
}

@MainActor
private final class StubCompletionDelegate: CodeSuggestionDelegate {
    func completionOnCursorMove(textView: TextViewController, cursorPosition: CursorPosition) -> [CodeSuggestionEntry]? {
        nil
    }

    func completionWindowApplyCompletion(
        item: CodeSuggestionEntry,
        textView: TextViewController,
        cursorPosition: CursorPosition?
    ) { }
}

@Suite("The editor's key chain has one order")
@MainActor
internal struct EditorKeyChainOrderTests {
    @Test("A coordinator that claims Escape gets it before the editor's own commands")
    func coordinatorClaimsEscapeFirst() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let coordinator = ClaimingCoordinator()
        coordinator.claimedKeyCodes = [kVK_Escape]
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        #expect(editor.claimKeyDown(escape, textViewHasFocus: true) == nil)
        #expect(coordinator.seenKeyCodes == [kVK_Escape])
    }

    // The reported defect: the editor's own Escape opens or dismisses the completion list and
    // consumes the key, so with two monitors racing it took Vim's Escape at random. The chain
    // offers it to the coordinator first, every time.
    @Test("An unclaimed Escape falls through to the editor, a claimed one never reaches it")
    func escapeFallsThroughOnlyWhenUnclaimed() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let delegate = StubCompletionDelegate()
        editor.completionDelegate = delegate
        let coordinator = ClaimingCoordinator()
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        #expect(editor.claimKeyDown(escape, textViewHasFocus: true) == nil)
        #expect(coordinator.seenKeyCodes == [kVK_Escape])

        coordinator.claimedKeyCodes = [kVK_Escape]
        #expect(editor.claimKeyDown(escape, textViewHasFocus: true) == nil)
    }

    // `Ctrl+[` is the workaround the reporter fell back on, and it has to stay a pass-through so
    // the coordinator's Vim engine keeps receiving it.
    @Test("Control-bracket is offered to the coordinator and claimed by nothing else")
    func controlBracketReachesTheCoordinator() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let coordinator = ClaimingCoordinator()
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let chord = try #require(
            Mock.keyDown(keyCode: kVK_ANSI_LeftBracket, characters: "[", modifiers: .control, in: window)
        )

        #expect(editor.claimKeyDown(chord, textViewHasFocus: true) === chord)
        #expect(coordinator.seenKeyCodes == [kVK_ANSI_LeftBracket])
    }

    @Test("Nothing is offered a key while the editor's own text view does not hold focus")
    func unfocusedEditorOffersNothing() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let coordinator = ClaimingCoordinator()
        coordinator.claimedKeyCodes = [kVK_Escape]
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        #expect(editor.claimKeyDown(escape, textViewHasFocus: false) === escape)
        #expect(coordinator.seenKeyCodes.isEmpty)
    }

    @Test("AppKit's find bar takes its own keys: with it focused the chain edits nothing")
    func findBarFocusEditsNothing() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let indent = try #require(
            Mock.keyDown(keyCode: kVK_ANSI_RightBracket, characters: "]", modifiers: .command, in: window)
        )
        let before = editor.textView.string

        #expect(editor.claimKeyDown(indent, textViewHasFocus: false) === indent)
        #expect(editor.textView.string == before)
    }

    // Xcode opens code completion on Escape and this editor follows it, so an idle Escape with
    // nothing claiming it is deliberately not a no-op.
    @Test("An idle Escape reaches the editor's own completion command")
    func idleEscapeOpensCompletions() throws {
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let delegate = StubCompletionDelegate()
        editor.completionDelegate = delegate
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        #expect(editor.claimKeyDown(escape, textViewHasFocus: true) == nil)
    }
}
