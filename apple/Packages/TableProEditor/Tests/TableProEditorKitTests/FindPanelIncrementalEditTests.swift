import AppKit
@testable import TableProEditorKit
import TableProTestSupport
import TableProTextEngine
import Testing

// Editing the document with the panel open re-searches the whole text off the main thread, so the matches end up
// equal to a full search of the text as it ends up. These pin that equality across the find methods and edit shapes.
@MainActor
struct FindPanelIncrementalEditTests {
    private let nonRegexMethods: [FindMethod] = [.contains, .matchesWord, .startsWith, .endsWith]

    private func shownEditor(
        _ text: String,
        method: FindMethod = .contains,
        find term: String
    ) throws -> (TextViewController, FindPanelViewModel) {
        let controller = Mock.loadedTextViewController(string: text)
        controller.setCursorPositions([CursorPosition(range: NSRange(location: 0, length: 0))])
        let model = try #require(controller.findViewController?.viewModel)
        controller.findViewController?.showFindPanel(animated: false)
        model.findMethod = method
        model.findText = term
        model.find()
        return (controller, model)
    }

    /// The matches a full search of `text` gives, from a throwaway editor so the search is the production path.
    private func fullMatches(_ text: String, method: FindMethod, find term: String) throws -> [NSRange] {
        let controller = Mock.loadedTextViewController(string: text)
        let model = try #require(controller.findViewController?.viewModel)
        model.findMethod = method
        model.findText = term
        model.find()
        return model.findMatches
    }

    private func assertParity(
        _ initial: String,
        method: FindMethod,
        term: String,
        edits: [(NSRange, String)],
        sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        let (controller, model) = try shownEditor(initial, method: method, find: term)
        for (range, string) in edits {
            controller.textView.replaceCharacters(in: range, with: string)
        }
        let truth = try fullMatches(controller.textView.string, method: method, find: term)
        // Every method re-searches off the main thread after the edit, so wait for the swap.
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth, "method \(method)", sourceLocation: sourceLocation)
    }

    @Test func insertAddingAMatch() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "test one\ntest two\nthree test",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [(NSRange(location: 8, length: 0), " test here")]
            )
        }
    }

    @Test func deleteRemovingAMatch() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "test one\ntest two\nthree test",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [(NSRange(location: 0, length: 4), "xxxx")]
            )
        }
    }

    @Test func insertingANewlineSplitsALine() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "alpha test beta test",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [(NSRange(location: 10, length: 0), "\n")]
            )
        }
    }

    @Test func deletingANewlineMergesLines() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "test\ntest\ntest",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [(NSRange(location: 4, length: 1), "")]
            )
        }
    }

    @Test func anEditFarFromTheMatchesShiftsThem() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "one\ntwo\nthree\ntest here\nand test",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [(NSRange(location: 0, length: 0), "PREFIX\n")]
            )
        }
    }

    @Test func twoSeparateEdits() async throws {
        for method in nonRegexMethods {
            try await assertParity(
                "test a\ntest b\ntest c",
                method: method,
                term: method == .startsWith ? "te" : (method == .endsWith ? "st" : "test"),
                edits: [
                    (NSRange(location: 7, length: 0), "test "),
                    (NSRange(location: 0, length: 0), "x")
                ]
            )
        }
    }

    @Test func caseSensitiveEditParity() async throws {
        let (controller, model) = try shownEditor("Test test TEST", method: .contains, find: "Test")
        model.matchCase = true
        model.find()
        controller.textView.replaceCharacters(in: NSRange(location: 5, length: 0), with: "Test ")
        let truth = try fullMatchesCaseSensitive(controller.textView.string, term: "Test")
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth)
    }

    private func fullMatchesCaseSensitive(_ text: String, term: String) throws -> [NSRange] {
        let controller = Mock.loadedTextViewController(string: text)
        let model = try #require(controller.findViewController?.viewModel)
        model.matchCase = true
        model.findText = term
        model.find()
        return model.findMatches
    }

    @Test func regularExpressionEditResolvesOffMain() async throws {
        let (controller, model) = try shownEditor("aa bb", method: .regularExpression, find: "a+")
        #expect(model.findMatches == [NSRange(location: 0, length: 2)])

        controller.textView.replaceCharacters(in: NSRange(location: 1, length: 0), with: "a")

        // The exact search runs off the main thread, so right after the edit the matches are not yet the final set.
        #expect(model.findMatches != [NSRange(location: 0, length: 3)])

        try await waitUntil { model.findMatches == [NSRange(location: 0, length: 3)] }
        #expect(model.findMatches == [NSRange(location: 0, length: 3)])
    }

    @Test func regularExpressionMultilineEditParity() async throws {
        let (controller, model) = try shownEditor("foo1\nfoo2\nfoo3", method: .regularExpression, find: "foo\\d")
        #expect(model.findMatches.count == 3)

        controller.textView.replaceCharacters(in: NSRange(location: 4, length: 0), with: "\nfoo9")
        let truth = try fullMatches(controller.textView.string, method: .regularExpression, find: "foo\\d")
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth)
        #expect(model.findMatches.count == 4)
    }

    // A literal term can span lines, so an edit on one of its lines can make or break a match. The off-main full
    // search picks that up the same as a regex does.
    @Test func multilineLiteralTermEditResolvesOffMain() async throws {
        let (controller, model) = try shownEditor("x foo\nbar y\nfoo\nbar", method: .contains, find: "foo\nbar")
        #expect(model.findMatches.count == 2)

        // Insert on the second line of the first match. The single-line path would drop that match.
        controller.textView.replaceCharacters(in: NSRange(location: 9, length: 0), with: "ZZ")
        let truth = try fullMatches(controller.textView.string, method: .contains, find: "foo\nbar")
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth)
        #expect(model.findMatches.count == 2)
    }

    // A Find Next during a pending off-main search resolves it first, so it navigates the matches as the text is now,
    // here the one the edit added, not the stale set.
    @Test func findNextWhilePendingRegexSearchNavigatesTheRealMatches() async throws {
        let (controller, model) = try shownEditor("x1 x2 x3 x4", method: .regularExpression, find: "x\\d")
        #expect(model.currentFindMatchIndex == 0)

        controller.textView.replaceCharacters(in: NSRange(location: 2, length: 0), with: " x9")
        model.moveToNextMatch()
        // The added match is present, so Find Next moved onto it off the first match.
        #expect(model.findMatches.count == 5)
        let navigated = try #require(model.currentFindMatchIndex)
        let navigatedLocation = model.findMatches[navigated].location

        try await waitUntil { model.findMatches.count == 5 }
        let current = try #require(model.currentFindMatchIndex)
        #expect(model.findMatches[current].location == navigatedLocation)
    }

    // Replace during a pending search edits the occurrence at the caret. It resolves the search first, so it reads the
    // matches as the text is now and lands on the match beside the caret, not a stale one.
    @Test func replaceDuringPendingSearchHitsTheMatchAtTheCaret() throws {
        let (controller, model) = try shownEditor("x1 x2", method: .regularExpression, find: "x\\d")
        model.moveToNextMatch()
        #expect(model.currentFindMatchIndex == 1)
        model.replaceText = "yy"

        controller.textView.replaceCharacters(in: NSRange(location: 4, length: 1), with: "3") // "x1 x2" -> "x1 x3"
        model.replace()

        #expect(controller.textView.string == "x1 yy")
    }

    // Ends With anchors on `$`, which holds before the document's final newline. Appending past that newline breaks
    // the match, but it sits on an earlier line than the edit, so only the off-main full search can drop it.
    @Test func endsWithAnchorEditResolvesOffMain() async throws {
        let (controller, model) = try shownEditor("foo!\n", method: .endsWith, find: "foo!")
        #expect(model.findMatches == [NSRange(location: 0, length: 4)])

        controller.textView.replaceCharacters(in: NSRange(location: 5, length: 0), with: "x")
        let truth = try fullMatches(controller.textView.string, method: .endsWith, find: "foo!")
        #expect(truth.isEmpty)
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth)
    }

    // Starts With anchors on `^`, which holds only at the start of a line. Inserting a newline before a document-start
    // match keeps the term but moves the anchor, so the off-main full search drops it.
    @Test func startsWithAnchorEditResolvesOffMain() async throws {
        let (controller, model) = try shownEditor("!foo", method: .startsWith, find: "!foo")
        #expect(model.findMatches == [NSRange(location: 0, length: 4)])

        controller.textView.replaceCharacters(in: NSRange(location: 0, length: 0), with: "\n")
        let truth = try fullMatches(controller.textView.string, method: .startsWith, find: "!foo")
        #expect(truth.isEmpty)
        try await waitUntil { model.findMatches == truth }
        #expect(model.findMatches == truth)
    }

    // Regaining find focus restores the match emphases, which selects the active match. With a search still pending it
    // resolves first and selects the match as the text is now, beside the caret.
    @Test func refocusDuringPendingSearchSelectsTheRealMatch() throws {
        let (controller, model) = try shownEditor("x1 x2", method: .regularExpression, find: "x\\d")
        model.moveToNextMatch()
        controller.textView.replaceCharacters(in: NSRange(location: 4, length: 1), with: "3") // "x1 x2" -> "x1 x3"
        #expect(model.researchPending)

        model.isFocused = true
        model.addMatchEmphases()

        #expect(!model.researchPending)
        let index = try #require(model.currentFindMatchIndex)
        #expect(model.findMatches[index] == NSRange(location: 3, length: 2)) // x3, beside the caret
    }

    // Replacing the document while a search is pending cancels that search before the storage swap, so its completion
    // cannot publish offsets from the old document into the new storage. The deferred re-search runs on the new text.
    @Test func replacingTheDocumentCancelsThePendingSearchBeforeTheSwap() async throws {
        let (controller, model) = try shownEditor("x1 x2", method: .regularExpression, find: "x\\d")
        controller.textView.replaceCharacters(in: NSRange(location: 5, length: 0), with: " x3")
        #expect(model.researchPending)

        controller.setText("ab x9 cd")

        #expect(!model.researchPending)
        #expect(model.researchWorkItem == nil)
        try await waitUntil { model.findMatches == [NSRange(location: 3, length: 2)] }
        #expect(model.findMatches == [NSRange(location: 3, length: 2)])
    }

    // Hiding the panel and editing switches to the deferred path, which cancels a search already scheduled so no
    // superseded scan keeps running or publishes offsets from the old text; the stale caret drives the next search.
    @Test func aHiddenEditCancelsAnAlreadyScheduledSearch() throws {
        let (controller, model) = try shownEditor("x1 x2", method: .regularExpression, find: "x\\d")
        controller.textView.replaceCharacters(in: NSRange(location: 5, length: 0), with: " x3")
        let scheduled = try #require(model.researchWorkItem)
        #expect(model.researchPending)

        model.isShowingFindPanel = false // panel closed and unfocused: the next edit takes the deferred path
        model.isFocused = false
        controller.textView.replaceCharacters(in: NSRange(location: 0, length: 0), with: "y")

        #expect(scheduled.isCancelled)
        #expect(!model.researchPending)
        #expect(model.researchWorkItem == nil)
        #expect(model.staleMatchesCaret != nil)
    }

    // Each edit cancels the search the one before it scheduled, so a fast typist starts one scan when the burst ends,
    // not one per key.
    @Test func anEditCancelsThePriorScheduledSearch() throws {
        let (controller, model) = try shownEditor("x1 x2 x3", method: .regularExpression, find: "x\\d")
        controller.textView.replaceCharacters(in: NSRange(location: 8, length: 0), with: " x4")
        let first = try #require(model.researchWorkItem)

        controller.textView.replaceCharacters(in: NSRange(location: 0, length: 0), with: "y")
        #expect(first.isCancelled)
        #expect(model.researchWorkItem !== first)
    }
}
