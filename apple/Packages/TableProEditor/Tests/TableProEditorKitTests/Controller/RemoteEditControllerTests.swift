import AppKit
@testable import TableProEditorKit
import TableProTextEngine
import Testing

@MainActor
private final class ShiftRecorder: TextViewCoordinator {
    var caretAfterShift: [Int] = []

    func prepareCoordinator(controller: TextViewController) { }

    func textViewDidApplyRemoteEdits(controller: TextViewController, shift: PositionShift) {
        caretAfterShift.append(controller.cursorPositions.first?.range.location ?? -1)
    }
}

@MainActor
struct RemoteEditControllerTests {
    private func edit(_ location: Int, _ length: Int = 0, _ string: String = "") -> TextReplacement {
        TextReplacement(range: NSRange(location: location, length: length), string: string)
    }

    @Test
    func aRemoteOpenBracketGetsNoClosingOne() {
        let controller = Mock.loadedTextViewController(string: "a  b")
        controller.applyRemoteEdits([edit(2, 0, "(")])
        #expect(controller.textView.string == "a ( b")
    }

    @Test
    func theTypingFiltersRunAgainAfterwards() {
        let controller = Mock.loadedTextViewController(string: "")
        controller.applyRemoteEdits([edit(0, 0, "x")])
        controller.textView.replaceCharacters(in: NSRange(location: 1, length: 0), with: "\t")
        #expect(controller.textView.string == "x    ")
    }

    @Test
    func coordinatorsHearOfItOnceWithTheCaretInPlace() {
        let recorder = ShiftRecorder()
        let controller = Mock.loadedTextViewController(string: "one two", coordinators: [recorder])
        controller.setCursorPositions([CursorPosition(range: NSRange(location: 4, length: 0))])
        controller.applyRemoteEdits([edit(0, 0, "-"), edit(2, 1)])
        #expect(recorder.caretAfterShift == [4])
        #expect(controller.cursorPositions.map(\.range) == [NSRange(location: 4, length: 0)])
    }

    @Test
    func aCollapsedFoldBetweenTwoEditsStaysCollapsed() throws {
        let controller = Mock.loadedTextViewController(string: "one\ntwo\nthree\nfour\nfive")
        let attachments = controller.textView.layoutManager.attachments
        attachments.add(FoldStandIn(), for: NSRange(location: 8, length: 5))
        controller.applyRemoteEdits([edit(0, 0, "zero\n"), edit(19, 0, "!")])
        let fold = try #require(attachments.getAttachmentsOverlapping(controller.textView.documentRange).first)
        #expect(fold.range == NSRange(location: 13, length: 5))
    }
}

private final class FoldStandIn: TextAttachment {
    var width: CGFloat = 10
    var isSelected = false

    func draw(in context: CGContext, rect: NSRect) { }
}
