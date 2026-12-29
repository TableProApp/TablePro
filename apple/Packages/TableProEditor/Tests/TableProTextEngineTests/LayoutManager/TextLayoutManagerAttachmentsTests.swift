//
//  TextLayoutManagerAttachmentsTests.swift
//  TableProTextEngine
//
//  Created by Khan Winter on 5/5/25.
//

import AppKit
@testable import TableProTextEngine
import Testing

@Suite
@MainActor
struct TextLayoutManagerAttachmentsTests {
    let textView: TextView
    let textStorage: NSTextStorage
    let layoutManager: TextLayoutManager

    init() throws {
        textView = TextView(string: "12\n45\n78\n01\n")
        textView.frame = NSRect(x: 0, y: 0, width: 1_000, height: 1_000)
        textStorage = textView.textStorage
        layoutManager = try #require(textView.layoutManager)
    }

    @Test
    func addAndGetAttachments() throws {
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 2, end: 8))
        #expect(layoutManager.attachments.getAttachmentsOverlapping(textView.documentRange).count == 1)
        #expect(layoutManager.attachments.getAttachmentsOverlapping(NSRange(start: 0, end: 3)).count == 1)
        #expect(layoutManager.attachments.getAttachmentsStartingIn(NSRange(start: 0, end: 3)).count == 1)
    }

    // MARK: - Edits

    @Test("An edit made in one transaction drops a placeholder inside it and moves the ones after it")
    func coalescedEditDropsAttachmentsItTouches() throws {
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 3, end: 5))
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 9, end: 11))

        textStorage.beginEditing()
        textStorage.replaceCharacters(in: NSRange(location: 6, length: 2), with: "xxxx")
        textStorage.replaceCharacters(in: NSRange(location: 0, length: 2), with: "yyyy")
        textStorage.endEditing()

        let remaining = layoutManager.attachments.getAttachmentsOverlapping(textView.documentRange).map(\.range)
        #expect(remaining == [NSRange(start: 13, end: 15)])
        #expect((textStorage.string as NSString).substring(with: NSRange(start: 13, end: 15)) == "01")
    }

    // MARK: - Uncovered Lines

    @Test("Lines a fold uncovers stay laid out when the pass that uncovers them also gets them highlighted")
    func uncoveredLinesSurviveHighlighting() throws {
        let scrollView = NSScrollView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        let textView = TextView(string: (0..<100).map { "line \($0)" }.joined(separator: "\n"), wrapLines: true)
        textView.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
        scrollView.documentView = textView
        textView.updateFrameIfNeeded()
        textView.layout()

        let layoutManager = try #require(textView.layoutManager)
        let firstHidden = try #require(layoutManager.textLineForIndex(1)?.range)
        let lastHidden = try #require(layoutManager.textLineForIndex(95)?.range)
        let uncovered = NSRange(start: lastHidden.max, end: textView.textStorage.length)

        // The highlighter styles the visible text when the frame changes.
        let token = NotificationCenter.default.addObserver(
            forName: NSView.frameDidChangeNotification,
            object: textView,
            queue: nil
        ) { _ in
            MainActor.assumeIsolated {
                textView.textStorage.addAttribute(.foregroundColor, value: NSColor.red, range: uncovered)
            }
        }
        defer { NotificationCenter.default.removeObserver(token) }

        layoutManager.attachments.add(
            DemoTextAttachment(),
            for: NSRange(start: firstHidden.max - 1, end: lastHidden.max - 1)
        )
        textView.layout()

        let color = textView.textStorage.attribute(.foregroundColor, at: uncovered.location, effectiveRange: nil)
        #expect(color as? NSColor == .red, "The fold has to change the frame for this to test anything")
        let lines = Array(layoutManager.linesInRange(uncovered))
        #expect(lines.count == 4)
        for line in lines {
            #expect(!line.data.lineFragments.isEmpty, "Line \(line.index + 1) is blank")
        }
    }

    // MARK: - Determine Visible Line Tests

    @Test(arguments: [0, 2])
    func determineVisibleLinesMovesEitherWay(_ startLine: Int) throws {
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 2, end: 8))

        let originalPosition = try #require(layoutManager.lineStorage.getLine(atIndex: startLine))
        let newPosition = try #require(layoutManager.determineVisiblePosition(for: originalPosition))

        #expect(newPosition.indexRange == 0...2)
        #expect(newPosition.position.range == NSRange(start: 0, end: 9))
    }

    @Test(arguments: [7, 5])
    func determineVisibleLinesMergesAttachmentsMeetingOrOverlapping(_ secondStart: Int) throws {
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 2, end: 7))
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: secondStart, end: 11))

        let originalPosition = try #require(layoutManager.lineStorage.getLine(atIndex: 2))
        let newPosition = try #require(layoutManager.determineVisiblePosition(for: originalPosition))

        #expect(newPosition.indexRange == 0...3)
        #expect(newPosition.position.range == NSRange(start: 0, end: 12))
    }

    // MARK: - Iterator Tests

    @Test
    func iterateWithAttachments() {
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 1, end: 2))

        let lines = layoutManager.linesStartingAt(0, until: 1_000)

        // Line "5" is from the trailing newline. That shows up as an empty line in the view.
        #expect(lines.map { $0.index } == [0, 1, 2, 3, 4])
    }

    @Test
    func iterateWithMultilineAttachments() {
        // Two attachments, meeting at the third line.
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 2, end: 7))
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 7, end: 11))

        let lines = layoutManager.linesStartingAt(0, until: 1_000)

        // Line "5" is from the trailing newline. That shows up as an empty line in the view.
        #expect(lines.map { $0.index } == [0, 4])
    }

    @Test
    func addingAttachmentThatMeetsEndOfLineMergesNextLine() throws {
        let height = try #require(layoutManager.textLineForOffset(0)).height
        layoutManager.attachments.add(DemoTextAttachment(), for: NSRange(start: 0, end: 3))

        // With bug: the line for offset 3 would be the 2nd line (index 1). They should be merged
        #expect(layoutManager.textLineForOffset(0)?.index == 0)
        #expect(layoutManager.textLineForOffset(3)?.index == 0)
    }
}
