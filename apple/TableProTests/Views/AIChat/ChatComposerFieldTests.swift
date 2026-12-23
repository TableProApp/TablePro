//
//  ChatComposerFieldTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

@MainActor
struct ChatComposerFieldTests {
    private func makeEditor(_ text: String, caret: Int) -> ChatComposerFieldEditor {
        let editor = ChatComposerFieldEditor()
        editor.string = text
        editor.setSelectedRange(NSRange(location: caret, length: 0))
        return editor
    }

    // The window's Undo routes into tab histories, so the composer answers Undo with its own typing.
    @Test("Typing undoes in the composer's own history, never the window's")
    func typingUndoStaysInTheComposer() {
        let editor = ChatComposerFieldEditor()
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 100),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = editor
        defer { window.orderOut(nil) }

        #expect(editor.undoManager !== window.undoManager)
        editor.insertText("select 1", replacementRange: NSRange(location: 0, length: 0))
        editor.breakUndoCoalescing()
        #expect(window.undoManager?.canUndo != true, "Typing landed in the window's history")

        let undo = NSMenuItem(title: "Undo", action: #selector(ChatComposerFieldEditor.undo(_:)), keyEquivalent: "z")
        #expect(editor.validateMenuItem(undo))
        editor.undo(nil)
        #expect(editor.string.isEmpty)

        editor.endUndoSession()
        #expect(editor.undoManager?.canRedo != true)
    }

    @Test("The field edits through its own editor")
    func fieldUsesItsOwnEditor() {
        let field = ChatComposerTextField(maxLines: 5)
        #expect(field.cell?.fieldEditor(for: field) === field.composerEditor)
        #expect(field.composerEditor.isFieldEditor)
        #expect(field.bezelStyle == .roundedBezel)
    }

    @Test("A slash pick into an empty composer leaves the caret after the command")
    func emptyComposerCaretFollowsText() {
        let editor = makeEditor("", caret: 0)
        editor.replaceAll(with: "/explain ")
        #expect(editor.string == "/explain ")
        #expect(editor.selectedRange() == NSRange(location: 9, length: 0))
    }

    @Test("A caret inside the text stays where it was, and one past the new end is clamped")
    func caretRules() {
        let inside = makeEditor("select 1", caret: 3)
        inside.replaceAll(with: "select 1 from t")
        #expect(inside.selectedRange() == NSRange(location: 3, length: 0))

        let past = makeEditor("select 1 from t", caret: 12)
        past.replaceAll(with: "select")
        #expect(past.selectedRange() == NSRange(location: 6, length: 0))
    }

    @Test("Height grows with content from one line and stops at maxLines")
    func heightClampsBetweenOneAndMaxLines() {
        let field = ChatComposerTextField(maxLines: 5)
        field.frame = NSRect(x: 0, y: 0, width: 260, height: 22)

        let empty = field.intrinsicContentSize.height
        field.stringValue = "one\ntwo\nthree"
        let threeLines = field.intrinsicContentSize.height
        field.stringValue = String(repeating: "line\n", count: 40)
        let clamped = field.intrinsicContentSize.height
        field.stringValue = String(repeating: "line\n", count: 200)
        let stillClamped = field.intrinsicContentSize.height

        #expect(empty < threeLines)
        #expect(threeLines < clamped)
        #expect(clamped == stillClamped)
        #expect(field.intrinsicContentSize.width == NSView.noIntrinsicMetric)
    }

    @Test("Return sends; Shift- and Option-Return add a line; Escape opens no word completion")
    func keys() {
        let textView = NSTextView()
        textView.isFieldEditor = true
        var sent = 0

        #expect(ChatComposerField.Coordinator.handle(#selector(NSResponder.insertNewline(_:)), in: textView, modifiers: []) { sent += 1 })
        #expect(sent == 1)
        #expect(textView.string.isEmpty)

        #expect(ChatComposerField.Coordinator.handle(#selector(NSResponder.insertNewline(_:)), in: textView, modifiers: .shift) { sent += 1 })
        #expect(ChatComposerField.Coordinator.handle(#selector(NSResponder.insertNewline(_:)), in: textView, modifiers: .option) { sent += 1 })
        #expect(sent == 1)
        #expect(textView.string == "\n\n")

        var cancelled = 0
        #expect(ChatComposerField.Coordinator.handle(
            #selector(NSResponder.cancelOperation(_:)), in: textView, modifiers: [], submit: {}, cancel: { cancelled += 1 }
        ))
        #expect(cancelled == 1)
        #expect(!ChatComposerField.Coordinator.handle(#selector(NSResponder.moveUp(_:)), in: textView, modifiers: []) {})
    }

    @Test("Typing @ offers the mention list for the word at the caret")
    func mentionCompletionOffersCandidates() throws {
        let editor = makeEditor("Show the latest @ord", caret: 20)
        let connectionId = UUID()
        var queries: [String] = []
        editor.mentionCandidates = { query in
            queries.append(query)
            return [MentionCandidate(item: .table(connectionId: connectionId, name: "orders"))]
        }

        let range = editor.rangeForUserCompletion
        #expect(range == NSRange(location: 16, length: 4))
        var index = -1
        let words = try #require(editor.completions(forPartialWordRange: range, indexOfSelectedItem: &index))
        #expect(words == ["orders"])
        #expect(queries == ["ord"])
        #expect(index == 0)
    }

    @Test("A pick removes the typed @query and attaches the item; Escape keeps the text and attaches nothing")
    func mentionPickAttaches() {
        let connectionId = UUID()
        let orders = MentionCandidate(item: .table(connectionId: connectionId, name: "orders"))

        let picking = makeEditor("Show @ord", caret: 9)
        var attached: [ContextItem] = []
        picking.mentionCandidates = { _ in [orders] }
        picking.onAttachMention = { attached.append($0) }
        var index = 0
        _ = picking.completions(forPartialWordRange: NSRange(location: 5, length: 4), indexOfSelectedItem: &index)
        picking.insertCompletion("orders", forPartialWordRange: NSRange(location: 5, length: 4), movement: NSTextMovement.other.rawValue, isFinal: false)
        #expect(picking.string == "Show @ord")
        picking.insertCompletion("orders", forPartialWordRange: NSRange(location: 5, length: 4), movement: NSTextMovement.return.rawValue, isFinal: true)
        #expect(picking.string == "Show ")
        #expect(attached == [orders.item])

        #expect(ChatComposerFieldEditor.pickedMention("orders", movement: NSTextMovement.cancel.rawValue, offered: [orders]) == nil)
        #expect(ChatComposerFieldEditor.pickedMention("@ord", movement: NSTextMovement.other.rawValue, offered: [orders]) == nil)
        #expect(ChatComposerFieldEditor.pickedMention("orders", movement: NSTextMovement.tab.rawValue, offered: [orders]) == orders.item)
    }

    @Test("A word with no @ before it is AppKit's own completion")
    func plainWordIsNotAMention() {
        let editor = makeEditor("select ord", caret: 10)
        editor.mentionCandidates = { _ in Issue.record("asked for mentions without an @"); return [] }
        #expect(editor.currentMention == nil)
    }

    @Test("While typing, the list opens for two or more matches, and for one only once its name is typed in full")
    func listOpensWhileTyping() {
        let connectionId = UUID()
        let orders = MentionCandidate(item: .table(connectionId: connectionId, name: "orders"))
        let items = MentionCandidate(item: .table(connectionId: connectionId, name: "order_items"))
        #expect(ChatComposerFieldEditor.opensListWhileTyping(query: "ord", candidates: [orders, items]))
        #expect(!ChatComposerFieldEditor.opensListWhileTyping(query: "ord", candidates: [orders]))
        #expect(ChatComposerFieldEditor.opensListWhileTyping(query: "Orders", candidates: [orders]))
        #expect(!ChatComposerFieldEditor.opensListWhileTyping(query: "x", candidates: []))
    }

    @Test("Escape over an @ is left to AppKit, which opens the list")
    func escapeOverMentionOpensList() {
        let editor = makeEditor("Show @ord", caret: 9)
        #expect(!ChatComposerField.Coordinator.handle(#selector(NSResponder.cancelOperation(_:)), in: editor, modifiers: []) {})
    }

    @Test("Two offered items with one name get titles that tell them apart, and a pick resolves to the right one")
    func duplicateNamesStayApart() {
        let connectionId = UUID()
        let table = MentionCandidate(item: .table(connectionId: connectionId, name: "orders"))
        let saved = MentionCandidate(item: .savedQuery(id: UUID(), name: "orders"))
        let titles = ChatComposerFieldEditor.completionTitles(for: [table, saved])
        #expect(titles == ["orders (Table)", "orders (Saved Query)"])
        #expect(ChatComposerFieldEditor.pickedMention("orders (Saved Query)", movement: NSTextMovement.return.rawValue, offered: [table, saved]) == saved.item)

        let twin = MentionCandidate(item: .savedQuery(id: UUID(), name: "orders"))
        #expect(Set(ChatComposerFieldEditor.completionTitles(for: [saved, twin])).count == 2)
    }

    @Test("Tab attaches the first match at the caret; with no @ it moves focus as usual")
    func tabAttachesFirstMatch() {
        let connectionId = UUID()
        let editor = makeEditor("Explain @ord", caret: 12)
        var attached: [ContextItem] = []
        editor.mentionCandidates = { _ in [MentionCandidate(item: .table(connectionId: connectionId, name: "orders"))] }
        editor.onAttachMention = { attached.append($0) }

        #expect(ChatComposerField.Coordinator.handle(#selector(NSResponder.insertTab(_:)), in: editor, modifiers: []) {})
        #expect(editor.string == "Explain ")
        #expect(attached == [.table(connectionId: connectionId, name: "orders")])

        let plain = makeEditor("Explain", caret: 7)
        #expect(!ChatComposerField.Coordinator.handle(#selector(NSResponder.insertTab(_:)), in: plain, modifiers: []) {})
    }
}
