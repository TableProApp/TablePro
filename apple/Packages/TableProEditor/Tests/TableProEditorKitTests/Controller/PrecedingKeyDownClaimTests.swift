//
//  PrecedingKeyDownClaimTests.swift
//  TableProEditorKitTests
//

import AppKit
import Carbon.HIToolbox
@testable import TableProEditorKit
import TableProTextEngine
import Testing

@MainActor
private final class RecordingCoordinator: TextViewCoordinator {
    private(set) var seenKeyCodes: [Int] = []

    func prepareCoordinator(controller: TextViewController) { }

    func textViewShouldClaimKeyDown(controller: TextViewController, event: NSEvent) -> NSEvent? {
        seenKeyCodes.append(Int(event.keyCode))
        return event
    }
}

// Each case sets and clears the process-wide claim without suspending, so no other main-actor case can see it set.
@MainActor
internal struct PrecedingKeyDownClaimTests {
    @Test("A claimed key reaches neither the coordinators nor the text")
    func claimedKeyStopsTheChain() throws {
        TextViewController.precedingKeyDownClaim = { $0.keyCode == UInt16(kVK_Tab) }
        defer { TextViewController.precedingKeyDownClaim = nil }
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT 1\nFROM t")
        editor.setCursorPositions([CursorPosition(range: NSRange(location: 0, length: 12))])
        let coordinator = RecordingCoordinator()
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let tab = try #require(Mock.keyDown(keyCode: kVK_Tab, characters: "\t", in: window))

        #expect(editor.claimKeyDown(tab, textViewHasFocus: true) == nil)
        #expect(coordinator.seenKeyCodes.isEmpty)
        #expect(editor.textView.string == "SELECT 1\nFROM t")
    }

    @Test("A claimed Escape is taken even while the text view does not hold focus")
    func claimedEscapeWithoutFocus() throws {
        TextViewController.precedingKeyDownClaim = { $0.keyCode == UInt16(kVK_Escape) }
        defer { TextViewController.precedingKeyDownClaim = nil }
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        #expect(editor.claimKeyDown(escape, textViewHasFocus: false) == nil)
    }

    @Test("An unclaimed key goes down the chain as before")
    func unclaimedKeyContinues() throws {
        TextViewController.precedingKeyDownClaim = { _ in false }
        defer { TextViewController.precedingKeyDownClaim = nil }
        let (window, editor) = Mock.focusedTextViewController(string: "SELECT ")
        let coordinator = RecordingCoordinator()
        editor.textCoordinators = [WeakCoordinator(coordinator)]
        let escape = try #require(Mock.keyDown(keyCode: kVK_Escape, characters: "\u{1b}", in: window))

        _ = editor.claimKeyDown(escape, textViewHasFocus: true)

        #expect(coordinator.seenKeyCodes == [kVK_Escape])
    }
}
