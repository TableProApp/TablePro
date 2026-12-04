//
//  FilterValueTextFieldTests.swift
//  TableProTests
//

import AppKit
import Foundation
import SwiftUI
@testable import TablePro
import TableProPluginKit
import Testing

struct FilterValueTextFieldTests {
    @Test("Prefix match is case-insensitive and preserves original case")
    func testSuggestions_prefixMatchCaseInsensitive() {
        let result = FilterValueTextField.suggestions(
            for: "na",
            in: ["id", "Name", "email"]
        )
        #expect(result == ["Name"])
    }

    @Test("No match returns empty")
    func testSuggestions_noMatchReturnsEmpty() {
        let result = FilterValueTextField.suggestions(
            for: "xyz",
            in: ["id", "Name", "email"]
        )
        #expect(result.isEmpty)
    }

    @Test("Single exact match is suppressed")
    func testSuggestions_singleExactMatchSuppressed() {
        let result = FilterValueTextField.suggestions(
            for: "name",
            in: ["name"]
        )
        #expect(result.isEmpty)
    }

    @Test("Multiple matches for common prefix preserve order")
    func testSuggestions_multipleMatchesForCommonPrefix() {
        let result = FilterValueTextField.suggestions(
            for: "created",
            in: ["created_at", "created_by", "name"]
        )
        #expect(result == ["created_at", "created_by"])
    }

    @Test("Empty input returns empty")
    func testSuggestions_emptyInputReturnsEmpty() {
        let result = FilterValueTextField.suggestions(
            for: "",
            in: ["id", "Name", "email"]
        )
        #expect(result.isEmpty)
    }

    @Test("Uppercase input case-insensitive exact match suppressed")
    func testSuggestions_uppercaseInputCaseInsensitive() {
        let result = FilterValueTextField.suggestions(
            for: "ID",
            in: ["id"]
        )
        #expect(result.isEmpty)
    }

    @Test("Partial prefix that does not equal full match still surfaces")
    func testSuggestions_partialPrefixDoesNotSuppress() {
        let result = FilterValueTextField.suggestions(
            for: "nam",
            in: ["name"]
        )
        #expect(result == ["name"])
    }

    @Test("Splice replaces only the token range and preserves surrounding text")
    func testSplice_replacesOnlyTokenRange() {
        let result = FilterValueTextField.splice(
            into: "id = 1 AND cre",
            range: NSRange(location: 11, length: 3),
            insertText: "created_at"
        )
        #expect(result?.text == "id = 1 AND created_at")
    }

    @Test("Splice places the caret after the inserted text")
    func testSplice_caretAfterInsertedText() {
        let result = FilterValueTextField.splice(
            into: "id = 1 AND cre",
            range: NSRange(location: 11, length: 3),
            insertText: "created_at"
        )
        #expect(result?.caret == 21)
    }

    @Test("Splice into the middle of an expression keeps the trailing text")
    func testSplice_keepsTrailingText() {
        let result = FilterValueTextField.splice(
            into: "sta AND id = 1",
            range: NSRange(location: 0, length: 3),
            insertText: "status"
        )
        #expect(result?.text == "status AND id = 1")
        #expect(result?.caret == 6)
    }

    @Test("Splice rejects an out-of-bounds range")
    func testSplice_outOfBoundsReturnsNil() {
        let result = FilterValueTextField.splice(
            into: "abc",
            range: NSRange(location: 5, length: 2),
            insertText: "x"
        )
        #expect(result == nil)
    }

    @Test("Escape dismisses the popup while it is up, then closes the bar")
    func testEscapeOutcome() {
        #expect(FilterValueTextField.escapeOutcome(popupVisible: true, recentlyDismissedPopup: false) == .dismissPopup)
        #expect(FilterValueTextField.escapeOutcome(popupVisible: false, recentlyDismissedPopup: true) == .consume)
        #expect(FilterValueTextField.escapeOutcome(popupVisible: false, recentlyDismissedPopup: false) == .closeBar)
    }

    @Test("Arrow keys move a fresh list and are consumed while it is stale")
    func testCommandOutcome_arrowKeys() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.moveDown(_:)),
                itemsAreFresh: true, hasSelection: false, hasFirstItem: true, submitsOnAccept: false
            ) == .moveSelection(1)
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.moveUp(_:)),
                itemsAreFresh: true, hasSelection: true, hasFirstItem: true, submitsOnAccept: false
            ) == .moveSelection(-1)
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.moveDown(_:)),
                itemsAreFresh: false, hasSelection: false, hasFirstItem: true, submitsOnAccept: false
            ) == .consume
        )
    }

    // #4867: Tab accepts the first match with nothing selected, matching the query editor; Return keeps
    // applying the filter.
    @Test("Tab accepts the first match when nothing is selected, Return still applies the filter")
    func testCommandOutcome_tabAcceptsFirstReturnApplies() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertTab(_:)),
                itemsAreFresh: true, hasSelection: false, hasFirstItem: true, submitsOnAccept: false
            ) == .acceptFirst
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertNewline(_:)),
                itemsAreFresh: true, hasSelection: false, hasFirstItem: true, submitsOnAccept: true
            ) == .passThrough
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertNewline(_:)),
                itemsAreFresh: true, hasSelection: false, hasFirstItem: true, submitsOnAccept: false
            ) == .passThrough
        )
    }

    // A request still in flight shows rows from the previous keystroke, so Tab is consumed rather than
    // accepting a stale row or moving focus, while Return still applies the current text.
    @Test("A stale list owns no accept key: Tab is consumed, Return falls through")
    func testCommandOutcome_staleListConsumesTabButNotReturn() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertTab(_:)),
                itemsAreFresh: false, hasSelection: false, hasFirstItem: true, submitsOnAccept: false
            ) == .consume
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertNewline(_:)),
                itemsAreFresh: false, hasSelection: true, hasFirstItem: true, submitsOnAccept: false
            ) == .passThrough
        )
    }

    @Test("A fresh but empty list leaves Tab with the field")
    func testCommandOutcome_tabPassesThroughWithNoItems() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertTab(_:)),
                itemsAreFresh: true, hasSelection: false, hasFirstItem: false, submitsOnAccept: false
            ) == .passThrough
        )
    }

    @Test("A selected suggestion takes Return, and submits only where accepting completes the value")
    func testCommandOutcome_selectedSuggestionTakesReturn() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertNewline(_:)),
                itemsAreFresh: true, hasSelection: true, hasFirstItem: true, submitsOnAccept: true
            ) == .accept(submitting: true)
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertNewline(_:)),
                itemsAreFresh: true, hasSelection: true, hasFirstItem: true, submitsOnAccept: false
            ) == .accept(submitting: false)
        )
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.insertTab(_:)),
                itemsAreFresh: true, hasSelection: true, hasFirstItem: true, submitsOnAccept: true
            ) == .accept(submitting: false)
        )
    }

    @Test("A command the popup does not own passes through to the field editor")
    func testCommandOutcome_passThrough() {
        #expect(
            FilterValueTextField.suggestionCommandOutcome(
                for: #selector(NSResponder.moveLeft(_:)),
                itemsAreFresh: true, hasSelection: true, hasFirstItem: true, submitsOnAccept: true
            ) == .passThrough
        )
    }

    // #4867: a caret move off the token (arrow key, click) makes the list obsolete, so it is dismissed and
    // Tab acts normally; a newer request only holds the keys until it lands.
    @Test("A caret move off the token marks the list caretMoved")
    func testCompletionCurrency_caretMove() {
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: 3, generation: 3, presentedCaret: 10, currentCaret: 10) == .current)
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: 3, generation: 3, presentedCaret: 10, currentCaret: 6) == .caretMoved)
        // A selection (no single caret) counts as moved.
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: 3, generation: 3, presentedCaret: 10, currentCaret: nil) == .caretMoved)
    }

    @Test("A newer request marks the shown list stalePending whatever the caret")
    func testCompletionCurrency_generation() {
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: 2, generation: 3, presentedCaret: 10, currentCaret: 10) == .stalePending)
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: nil, generation: 3, presentedCaret: nil, currentCaret: nil) == .stalePending)
    }

    @Test("A static list is current whatever the caret")
    func testCompletionCurrency_staticIgnoresCaret() {
        #expect(FilterValueTextField.completionCurrency(
            presentedGeneration: 1, generation: 1, presentedCaret: nil, currentCaret: 42) == .current)
    }

    @Test("An unselected list is entered from the end the arrow points away from")
    func testSelection_entersFromTheArrowEnd() {
        #expect(FilterValueTextField.selection(movedBy: 1, from: nil, count: 3) == 0)
        #expect(FilterValueTextField.selection(movedBy: -1, from: nil, count: 3) == 2)
    }

    @Test("Movement inside the list clamps at both ends")
    func testSelection_clampsInsideTheList() {
        #expect(FilterValueTextField.selection(movedBy: 1, from: 1, count: 3) == 2)
        #expect(FilterValueTextField.selection(movedBy: 1, from: 2, count: 3) == 2)
        #expect(FilterValueTextField.selection(movedBy: -1, from: 1, count: 3) == 0)
        #expect(FilterValueTextField.selection(movedBy: -1, from: 0, count: 3) == 0)
    }

    @Test("An empty list has nothing to select")
    func testSelection_emptyListSelectsNothing() {
        #expect(FilterValueTextField.selection(movedBy: 1, from: nil, count: 0) == nil)
        #expect(FilterValueTextField.selection(movedBy: -1, from: 0, count: 0) == nil)
    }

    // #2927: a first row selected on open took Return, so the filter went unapplied. No debounce wait here.
    @MainActor
    @Test("Return applies the filter while the list is open and unselected")
    func testReturn_appliesTheFilterWhileNothingIsSelected() throws {
        let harness = try SuggestionHarness(values: ["alpha", "alphabet"])
        defer { harness.close() }
        harness.type("alph")

        #expect(harness.send(#selector(NSResponder.insertNewline(_:))))
        #expect(harness.text == "alph")
        #expect(harness.submitted == "alph")
    }

    @MainActor
    @Test("Arrowing to a suggestion gives the list Return back")
    func testReturn_acceptsTheSuggestionTheUserSelected() throws {
        let harness = try SuggestionHarness(values: ["alpha", "alphabet"])
        defer { harness.close() }
        harness.type("alph")

        #expect(harness.send(#selector(NSResponder.moveDown(_:))))
        #expect(harness.send(#selector(NSResponder.insertNewline(_:))))
        #expect(harness.text == "alpha")
        #expect(harness.submitted == "alpha")
    }

    // #4867: Tab now accepts the first match with nothing selected, without applying the filter.
    @MainActor
    @Test("Tab accepts the first match when nothing is selected")
    func testTab_acceptsTheFirstMatchWhenNothingIsSelected() throws {
        let harness = try SuggestionHarness(values: ["alpha", "alphabet"])
        defer { harness.close() }
        harness.type("alph")

        #expect(harness.send(#selector(NSResponder.insertTab(_:))))
        #expect(harness.text == "alpha")
        #expect(harness.submitted == nil)
    }

    @MainActor
    @Test("Typing past the last match closes the list and leaves the keys with the field")
    func testNoMatches_closeTheListAndLeaveTheKeys() throws {
        let harness = try SuggestionHarness(values: ["alpha"])
        defer { harness.close() }
        harness.type("alph")
        harness.type("zzz")

        #expect(!harness.send(#selector(NSResponder.moveDown(_:))))
        #expect(harness.send(#selector(NSResponder.insertNewline(_:))))
        #expect(harness.submitted == "zzz")
    }

    @Test("Option-Command with Return or keypad Enter applies a row alone")
    func testApplyAloneKey_optionCommandReturnOrEnter() {
        #expect(FilterValueTextField.isApplyAloneKey(characters: "\r", modifierFlags: [.option, .command]))
        #expect(FilterValueTextField.isApplyAloneKey(characters: "\u{3}", modifierFlags: [.option, .command, .numericPad]))
        #expect(FilterValueTextField.isApplyAloneKey(characters: "\r", modifierFlags: [.option, .command, .capsLock]))
        #expect(FilterValueTextField.isApplyAloneKey(characters: "\u{3}", modifierFlags: [.option, .command, .function]))
    }

    @Test("Return with any other modifiers, or another key, does not apply a row alone")
    func testApplyAloneKey_otherChordsDoNot() {
        let chords: [(name: String, flags: NSEvent.ModifierFlags)] = [
            ("Command-Return", [.command]),
            ("Shift-Command-Return", [.shift, .command]),
            ("Option-Return", [.option]),
            ("Option-Shift-Command-Return", [.option, .shift, .command]),
            ("Control-Option-Command-Return", [.control, .option, .command]),
        ]
        for chord in chords {
            #expect(!FilterValueTextField.isApplyAloneKey(characters: "\r", modifierFlags: chord.flags), "\(chord.name)")
        }
        #expect(!FilterValueTextField.isApplyAloneKey(characters: "a", modifierFlags: [.option, .command]))
        #expect(!FilterValueTextField.isApplyAloneKey(characters: nil, modifierFlags: [.option, .command]))
    }

    @MainActor
    @Test("Option-Command-Return in the field runs its row's Apply Only This Filter, and is not taken without one")
    func testApplyAloneKey_reachesTheRow() throws {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: [.option, .command],
            timestamp: 0,
            windowNumber: 0,
            context: nil,
            characters: "\r",
            charactersIgnoringModifiers: "\r",
            isARepeat: false,
            keyCode: 36
        ))
        let coordinator = FilterValueTextField(text: .constant("a"), focusedId: .constant(nil), identity: UUID())
            .makeCoordinator()
        #expect(!coordinator.handleKeyEquivalent(event))

        let counter = ApplyAloneCounter()
        coordinator.onApplyAlone = { counter.count += 1 }

        #expect(coordinator.handleKeyEquivalent(event))
        #expect(counter.count == 1)
    }

    @MainActor
    private final class ApplyAloneCounter {
        var count = 0
    }

    @MainActor
    private final class SuggestionHarness {
        private let control = NSTextField(frame: NSRect(x: 20, y: 50, width: 300, height: 24))
        private let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 400, height: 120),
            styleMask: [.titled], backing: .buffered, defer: false
        )
        private let coordinator: FilterValueTextField.Coordinator
        private let box = Box()

        private final class Box {
            var text = ""
            var submitted: String?
        }

        var text: String { box.text }
        var submitted: String? { box.submitted }

        init(values: [String]) throws {
            let box = self.box
            let field = FilterValueTextField(
                text: Binding(get: { box.text }, set: { box.text = $0 }),
                focusedId: .constant(nil),
                identity: UUID(),
                completionSource: .staticValues(values),
                onSubmit: { box.submitted = box.text }
            )
            coordinator = field.makeCoordinator()
            window.contentView?.addSubview(control)
            coordinator.textField = control
        }

        func close() {
            coordinator.dismissSuggestions()
            window.orderOut(nil)
        }

        func type(_ value: String) {
            control.stringValue = value
            coordinator.controlTextDidChange(
                Notification(name: NSControl.textDidChangeNotification, object: control)
            )
        }

        func send(_ command: Selector) -> Bool {
            coordinator.control(control, textView: NSTextView(), doCommandBy: command)
        }
    }

    @Test("Escape dismisses the popup when one is visible")
    func testEscapeOutcome_dismissesVisiblePopup() {
        #expect(FilterValueTextField.escapeOutcome(popupVisible: true, recentlyDismissedPopup: false) == .dismissPopup)
        #expect(FilterValueTextField.escapeOutcome(popupVisible: true, recentlyDismissedPopup: true) == .dismissPopup)
    }

    @Test("The Escape right after dismissing the popup is consumed, keeping the filter bar open")
    func testEscapeOutcome_consumesGraceEscape() {
        #expect(FilterValueTextField.escapeOutcome(popupVisible: false, recentlyDismissedPopup: true) == .consume)
    }

    @Test("A clean Escape with no popup closes the filter bar")
    func testEscapeOutcome_closesBar() {
        #expect(FilterValueTextField.escapeOutcome(popupVisible: false, recentlyDismissedPopup: false) == .closeBar)
    }

    // MARK: - Auto-pairing (#4867)

    private static let pairs: [(open: String, close: String)] = [
        ("(", ")"), ("[", "]"), ("{", "}"), ("\"", "\""), ("'", "'")
    ]

    @Test("Typing an opener inserts its closer with the caret between")
    func testAutoPair_insertsPair() {
        for pair in Self.pairs {
            let edit = FilterValueTextField.autoPair(
                in: "" as NSString, selection: NSRange(location: 0, length: 0), typed: pair.open
            )
            #expect(edit?.replacement == pair.open + pair.close, "\(pair.open)")
            #expect(edit?.range == NSRange(location: 0, length: 0))
            #expect(edit?.selection == NSRange(location: 1, length: 0))
        }
    }

    @Test("Typing a closer already under the caret steps over it")
    func testAutoPair_stepsOverCloser() {
        let edit = FilterValueTextField.autoPair(
            in: "()" as NSString, selection: NSRange(location: 1, length: 0), typed: ")"
        )
        #expect(edit?.replacement == "")
        #expect(edit?.selection == NSRange(location: 2, length: 0))
    }

    @Test("Typing a second quote under the caret steps over it instead of doubling")
    func testAutoPair_stepsOverQuote() {
        let edit = FilterValueTextField.autoPair(
            in: "''" as NSString, selection: NSRange(location: 1, length: 0), typed: "'"
        )
        #expect(edit?.replacement == "")
        #expect(edit?.selection == NSRange(location: 2, length: 0))
    }

    @Test("Typing an opener around a selection wraps it, keeping the selection inside")
    func testAutoPair_wrapsSelection() {
        let edit = FilterValueTextField.autoPair(
            in: "abc" as NSString, selection: NSRange(location: 0, length: 3), typed: "'"
        )
        #expect(edit?.replacement == "'abc'")
        #expect(edit?.range == NSRange(location: 0, length: 3))
        #expect(edit?.selection == NSRange(location: 1, length: 3))
    }

    @Test("Typing a plain character or an unmatched closer falls through")
    func testAutoPair_fallsThrough() {
        #expect(FilterValueTextField.autoPair(
            in: "" as NSString, selection: NSRange(location: 0, length: 0), typed: "a"
        ) == nil)
        #expect(FilterValueTextField.autoPair(
            in: "a" as NSString, selection: NSRange(location: 1, length: 0), typed: ")"
        ) == nil)
    }

    @Test("Backspace between an empty pair deletes both characters")
    func testDeletePair_deletesEmptyPair() {
        for pair in Self.pairs {
            let text = (pair.open + pair.close) as NSString
            let edit = FilterValueTextField.deletePair(in: text, selection: NSRange(location: 1, length: 0))
            #expect(edit?.range == NSRange(location: 0, length: 2), "\(pair.open)")
            #expect(edit?.replacement == "")
            #expect(edit?.selection == NSRange(location: 0, length: 0))
        }
    }

    @Test("Backspace that is not between a pair falls through")
    func testDeletePair_fallsThrough() {
        #expect(FilterValueTextField.deletePair(in: "ab" as NSString, selection: NSRange(location: 1, length: 0)) == nil)
        #expect(FilterValueTextField.deletePair(in: "()" as NSString, selection: NSRange(location: 0, length: 0)) == nil)
    }

    // The field's own FilterFieldEditor, installed by makeFirstResponder through the cell. (Driving a
    // keystroke end to end is not asserted here: the field editor's editing session is set up lazily and
    // unreliably offscreen; the autoPair/deletePair tests above own the pairing behavior, and the real app
    // always has a live session by the time the user types.)
    @MainActor
    private func rawSQLFieldEditor(
        autoPairs: Bool
    ) throws -> (window: NSWindow, editor: FilterValueTextField.FilterFieldEditor) {
        let field = FilterValueTextField.SubstitutionDisabledTextField()
        field.setAutoPairsBrackets(autoPairs)
        field.frame = NSRect(x: 0, y: 0, width: 200, height: 24)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 220, height: 60),
            styleMask: [.titled], backing: .buffered, defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView?.addSubview(field)
        #expect(window.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? FilterValueTextField.FilterFieldEditor)
        return (window, editor)
    }

    private final class UndoFlag { var undone = false }

    // ⌘Z is routed to its action, undo:, which the editor handles while first responder; it drives the
    // field's own history, apart from the window's (which the browse Undo is retargeted to). So typing in
    // the filter is not undone against the grid.
    @MainActor
    @Test("Edit > Undo in the raw-SQL field uses the field's own history, not the window's")
    func testFieldEditor_undoRoutesToFieldHistory() throws {
        let (window, editor) = try rawSQLFieldEditor(autoPairs: true)
        defer { window.orderOut(nil) }

        #expect(editor.allowsUndo)
        #expect(editor.undoManager !== window.undoManager)

        let flag = UndoFlag()
        editor.undoManager?.beginUndoGrouping()
        editor.undoManager?.registerUndo(withTarget: flag) { $0.undone = true }
        editor.undoManager?.endUndoGrouping()

        let item = NSMenuItem(
            title: "", action: #selector(FilterValueTextField.FilterFieldEditor.undo(_:)), keyEquivalent: ""
        )
        #expect(editor.validateMenuItem(item))
        editor.undo(nil)
        #expect(flag.undone)
    }

    // An external value set and the end of editing clear the history; a completion commit does not call
    // this, so ⌘Z still reverts an accepted completion.
    @MainActor
    @Test("Ending the editing session clears the field's typing-undo history")
    func testFieldEditor_endUndoSessionClearsHistory() throws {
        let (window, editor) = try rawSQLFieldEditor(autoPairs: true)
        defer { window.orderOut(nil) }

        editor.undoManager?.beginUndoGrouping()
        editor.undoManager?.registerUndo(withTarget: UndoFlag()) { $0.undone = true }
        editor.undoManager?.endUndoGrouping()
        #expect(editor.undoManager?.canUndo == true)

        editor.endUndoSession()
        #expect(editor.undoManager?.canUndo == false)
    }

    @MainActor
    @Test("Pairing is on for the raw-SQL field and off for a value field")
    func testFieldEditor_pairingScopedToRawSQL() throws {
        let (rawWindow, rawEditor) = try rawSQLFieldEditor(autoPairs: true)
        defer { rawWindow.orderOut(nil) }
        #expect(rawEditor.autoPairsBrackets)

        let (valueWindow, valueEditor) = try rawSQLFieldEditor(autoPairs: false)
        defer { valueWindow.orderOut(nil) }
        #expect(!valueEditor.autoPairsBrackets)
    }
}
