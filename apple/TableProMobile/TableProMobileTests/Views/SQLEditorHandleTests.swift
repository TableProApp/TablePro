import Foundation
import SwiftUI
@testable import TableProMobile
import TableProModels
import TableProQuery
import Testing
import UIKit

@MainActor
@Suite(.serialized, .timeLimit(.minutes(1)))
struct SQLEditorHandleTests {
    private static let script = "SELECT 1 AS a;\nSELECT 2 AS b;\nSELECT 3 AS c;"
    private static let first = NSRange(location: 0, length: 14)
    private static let second = NSRange(location: 15, length: 14)

    @Test("Run reads the caret and the selection from the editor as they stand")
    func runTargetReadsTheLiveEditor() throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }

        editor.textView.selectedRange = NSRange(location: 20, length: 0)
        #expect(editor.handle.runTarget() == .statement("SELECT 2 AS b;", range: Self.second))

        editor.textView.selectedRange = Self.first
        #expect(editor.handle.runTarget() == .selection("SELECT 1 AS a;"))
    }

    @Test("Leaving the editor collapses the selection to its start")
    func endingEditingCollapsesTheSelection() throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = Self.second
        #expect(editor.handle.runTarget() == .selection("SELECT 2 AS b;"))

        editor.textView.resignFirstResponder()
        #expect(editor.textView.selectedRange == NSRange(location: 15, length: 0))
        #expect(editor.handle.runTarget() == .statement("SELECT 2 AS b;", range: Self.second))
    }

    @Test("The menu hears of a selection and of its end")
    func selectionIsPublished() async throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = Self.first
        await ObservedCondition.wait { editor.handle.hasSelection }

        editor.textView.selectedRange = NSRange(location: 3, length: 0)
        await ObservedCondition.wait { !editor.handle.hasSelection }
    }

    @Test("The band covers the statement at the caret and follows the caret")
    func bandFollowsTheCaret() throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = NSRange(location: 20, length: 0)
        #expect(editor.bandedRanges() == [Self.second])

        editor.textView.selectedRange = NSRange(location: 3, length: 0)
        #expect(editor.bandedRanges() == [Self.first])
        #expect(editor.textView.textLayoutManager != nil)
    }

    @Test("The band is drawn on the caret's statement when the editor opens and after each move, and nowhere else")
    func bandIsRedrawnWhenTheCaretMoves() async throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        // Setting the text leaves the caret at its end, so the first step checks the band the editor opened with.
        try #require(editor.textView.selectedRange == NSRange(location: 44, length: 0))
        for (caret, banded) in [(44, 38), (3, 8), (44, 38), (20, 23)] {
            editor.textView.selectedRange = NSRange(location: caret, length: 0)
            let drawing = try editor.drawing()
            let found = try [8, 23, 38].filter { try drawing.hasBand(atCharacter: $0) }
            #expect(found == [banded], "caret at \(caret), attribute on \(editor.bandedRanges())")
            if found != [banded] {
                // #5673: the later picture shows whether the band was late or never came.
                Attachment.record(try #require(drawing.image.pngData()), named: "caret-\(caret).png")
                await nextMainQueueTurn()
                Attachment.record(try #require(editor.drawing().image.pngData()), named: "caret-\(caret)-later.png")
            }
        }
    }

    @Test("A selection hides the band")
    func selectionHidesTheBand() throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = NSRange(location: 15, length: 6)
        #expect(editor.bandedRanges().isEmpty)
    }

    @Test("Past the length where colouring stops there is no band, and Run still finds the statement")
    func longTextHasNoBand() throws {
        let text = String(repeating: "SELECT 1;\n", count: SQLSyntaxHighlighter.maxHighlightLength / 10 + 1)
        let editor = try HostedEditor(text: text)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = NSRange(location: 3, length: 0)
        #expect(editor.bandedRanges().isEmpty)
        #expect(editor.handle.runTarget() == .statement("SELECT 1;", range: NSRange(location: 0, length: 9)))
    }

    @Test("A semicolon typed inside the band leaves no band on the text after it")
    func semicolonInsideTheBandLeavesNoResidue() async throws {
        let editor = try HostedEditor(text: Self.script)
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = NSRange(location: 23, length: 0)
        #expect(editor.bandedRanges() == [Self.second])

        editor.textView.insertText(";")
        let cut = NSRange(location: 15, length: 9)
        #expect(editor.bandedRanges() == [cut])

        await nextMainQueueTurn()
        editor.textView.layoutIfNeeded()
        #expect(editor.bandedRanges() == [cut])
        #expect(editor.textView.textLayoutManager != nil)
    }

    @Test("Run with nothing at the caret leaves a note that outlasts the resign and goes with the next edit")
    func nothingToRunNoteLastsUntilAnEdit() async throws {
        let editor = try HostedEditor(text: "SELECT 1;\n")
        defer { editor.tearDown() }
        try editor.focus()

        editor.textView.selectedRange = NSRange(location: 10, length: 0)
        #expect(editor.handle.runTarget() == .nothing)
        #expect(editor.bandedRanges().isEmpty)

        editor.handle.noteNothingToRun()
        await ObservedCondition.wait { editor.handle.runNote != nil }

        editor.textView.resignFirstResponder()
        await nextMainQueueTurn()
        #expect(editor.handle.runNote != nil)

        try editor.focus()
        editor.textView.insertText("S")
        await ObservedCondition.wait { editor.handle.runNote == nil }
    }

    @Test("Text set from outside the editor moves the band and drops the note")
    func externalTextMovesTheBand() async throws {
        let editor = try HostedEditor(text: "SELECT 1;\n")
        defer { editor.tearDown() }

        editor.textView.selectedRange = NSRange(location: 10, length: 0)
        editor.handle.noteNothingToRun()
        await ObservedCondition.wait { editor.handle.runNote != nil }

        editor.model.text = "SELECT 9;"
        await ObservedCondition.wait { editor.handle.runNote == nil }
        #expect(editor.bandedRanges() == [NSRange(location: 0, length: 9)])
    }

    @Test("A selection for text still on its way through the binding lands once the editor shows that text")
    func selectionWaitsForItsText() async throws {
        let editor = try HostedEditor(text: "")
        defer { editor.tearDown() }
        let text = "SELECT 1;\n\nSELECT 2;"

        editor.handle.select(NSRange(location: 20, length: 0), onceTextIs: text)
        #expect(editor.textView.selectedRange == NSRange(location: 0, length: 0))

        editor.model.text = text
        // The text view is UIKit, not observed, so this waits a few main-queue turns for SwiftUI's update.
        for _ in 0..<100 where editor.textView.text != text {
            await nextMainQueueTurn()
        }
        try #require(editor.textView.text == text)
        #expect(editor.textView.selectedRange == NSRange(location: 20, length: 0))
        guard case .statement(let statement, _) = editor.handle.runTarget() else {
            Issue.record("expected the caret's statement")
            return
        }
        #expect(statement == "SELECT 2;")
    }

    @Test("A saved query opened into the editor runs on Run, though its SQL ends in a newline")
    func openedSavedQueryRuns() async throws {
        let editor = try HostedEditor(text: "")
        defer { editor.tearDown() }

        editor.handle.noteNothingToRun()
        await ObservedCondition.wait { editor.handle.runNote != nil }

        editor.model.text = SavedQueryDraft.editorText(opening: "SELECT 1;\n")
        await ObservedCondition.wait { editor.handle.runNote == nil }
        #expect(editor.handle.runTarget() == .statement("SELECT 1;", range: NSRange(location: 0, length: 9)))
        #expect(editor.bandedRanges() == [NSRange(location: 0, length: 9)])
    }

    private func nextMainQueueTurn() async {
        await withCheckedContinuation { continuation in
            DispatchQueue.main.async { continuation.resume() }
        }
    }
}

@MainActor
@Observable
private final class EditorModel {
    var text: String
    var isFocused = false

    init(text: String) {
        self.text = text
    }
}

private struct EditorRoot: View {
    let model: EditorModel
    let handle: SQLEditorHandle

    var body: some View {
        @Bindable var model = model
        // Read here so a text set from outside re-renders the editor, as the @State query does in QueryEditorView.
        let _ = model.text
        SQLHighlightTextView(text: $model.text, isFocused: $model.isFocused, handle: handle)
            .frame(height: 320)
    }
}

@MainActor
private struct HostedEditor {
    let window: UIWindow
    let model: EditorModel
    let handle: SQLEditorHandle
    let textView: UITextView

    init(text: String) throws {
        let scene = try #require(
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first
        )
        let model = EditorModel(text: text)
        let handle = SQLEditorHandle()
        handle.databaseType = .sqlite
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(rootView: EditorRoot(model: model, handle: handle))
        window.makeKeyAndVisible()
        window.layoutIfNeeded()

        self.window = window
        self.model = model
        self.handle = handle
        textView = try #require(handle.textView, "the editor never attached its text view")
        try #require(textView.text == text)
    }

    func focus() throws {
        try #require(textView.becomeFirstResponder(), "the editor did not take first responder")
    }

    func bandedRanges() -> [NSRange] {
        guard let manager = textView.textLayoutManager, let content = manager.textContentManager else { return [] }
        let start = manager.documentRange.location
        var ranges: [NSRange] = []
        manager.enumerateRenderingAttributes(from: start, reverse: false) { _, attributes, range in
            guard attributes[.backgroundColor] is UIColor else { return true }
            let location = content.offset(from: start, to: range.location)
            let length = content.offset(from: range.location, to: range.endLocation)
            if let last = ranges.last, NSMaxRange(last) == location {
                ranges[ranges.count - 1].length += length
            } else {
                ranges.append(NSRange(location: location, length: length))
            }
            return true
        }
        return ranges
    }

    // The text view alone, not the window: the editor moves inside the window when the keyboard comes up.
    func drawing() throws -> EditorDrawing {
        window.layoutIfNeeded()
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.preferredRange = .standard
        var isComplete = false
        let image = UIGraphicsImageRenderer(bounds: textView.bounds, format: format).image { _ in
            isComplete = textView.drawHierarchy(in: textView.bounds, afterScreenUpdates: true)
        }
        try #require(isComplete, "the editor's picture is incomplete")
        return EditorDrawing(image: image, textView: textView)
    }

    func tearDown() {
        textView.resignFirstResponder()
        window.isHidden = true
        window.rootViewController = nil
    }
}

@MainActor
private struct EditorDrawing {
    let image: UIImage
    let textView: UITextView

    // Compares the pixel under a space with one in the left inset of its line, which the band never reaches.
    func hasBand(atCharacter offset: Int) throws -> Bool {
        let start = try #require(textView.position(from: textView.beginningOfDocument, offset: offset))
        let end = try #require(textView.position(from: start, offset: 1))
        let rect = textView.firstRect(for: try #require(textView.textRange(from: start, to: end)))
        let inside = try pixel(at: CGPoint(x: rect.midX, y: rect.midY))
        let inset = textView.bounds.minX + textView.textContainerInset.left / 2
        let outside = try pixel(at: CGPoint(x: inset, y: rect.midY))
        return inside != outside
    }

    private func pixel(at point: CGPoint) throws -> [UInt8] {
        let picture = try #require(image.cgImage)
        let column = Int(point.x - textView.bounds.minX)
        let row = Int(point.y - textView.bounds.minY)
        try #require((0..<picture.width).contains(column), "\(point) is off the picture")
        try #require((0..<picture.height).contains(row), "\(point) is off the picture")
        let data = try #require(picture.dataProvider?.data as Data?)
        let size = picture.bitsPerPixel / 8
        let first = row * picture.bytesPerRow + column * size
        return Array(data[first..<first + size])
    }
}
