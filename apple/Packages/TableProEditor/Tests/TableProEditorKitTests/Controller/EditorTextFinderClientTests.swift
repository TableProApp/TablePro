import AppKit
@testable import TableProEditorKit
import TableProTextEngine
import Testing

@MainActor
struct EditorTextFinderClientTests {
    private func client(_ string: String) throws -> (NSWindow, TextViewController, EditorTextFinderClient) {
        let (window, editor) = Mock.focusedTextViewController(string: string)
        let client = try #require(editor.textFinderClient)
        client.refreshIfStale()
        return (window, editor, client)
    }

    @Test("The finder reads a copy of the text, taken again after an edit")
    func readsACopyOfTheText() throws {
        let (window, editor, client) = try client("SELECT 1")
        defer { window.orderOut(nil) }
        #expect(client.string == "SELECT 1")

        editor.textView.replaceCharacters(in: NSRange(location: 7, length: 1), with: "2")
        client.refreshIfStale()
        #expect(client.string == "SELECT 2")
    }

    @Test("A match the finder selects becomes the editor's selection")
    func selectingAMatchMovesTheCaret() throws {
        let (window, editor, client) = try client("SELECT id FROM orders")
        defer { window.orderOut(nil) }

        client.selectedRanges = [NSValue(range: NSRange(location: 15, length: 6))]

        #expect(client.firstSelectedRange == NSRange(location: 15, length: 6))
        #expect(editor.cursorPositions.first?.range == NSRange(location: 15, length: 6))
    }

    @Test("Replace All lands as one edit and one undo step")
    func replaceAllIsOneUndoStep() throws {
        let (window, editor, client) = try client("a b a b a")
        defer { window.orderOut(nil) }
        let ranges = [0, 4, 8].map { NSValue(range: NSRange(location: $0, length: 1)) }

        #expect(client.shouldReplaceCharacters(inRanges: ranges, with: ["x", "x", "x"]))
        for value in ranges.reversed() {
            client.replaceCharacters(in: value.rangeValue, with: "x")
        }
        client.didReplaceCharacters()

        #expect(editor.textView.string == "x b x b x")
        #expect(client.string == "x b x b x")
        editor.textView.undoManager?.undo()
        #expect(editor.textView.string == "a b a b a")
    }

    @Test("A read-only editor refuses a replace")
    func readOnlyRefusesReplace() throws {
        let (window, editor, client) = try client("SELECT 1")
        defer { window.orderOut(nil) }
        editor.textView.isEditable = false

        #expect(!client.shouldReplaceCharacters(inRanges: [NSValue(range: NSRange(location: 0, length: 6))], with: [""]))
    }

    @Test("The finder gets rects for a match and the visible text")
    func feedbackGeometry() throws {
        let (window, editor, client) = try client("SELECT id FROM orders")
        defer { window.orderOut(nil) }
        _ = editor.textView.layoutManager.layoutLines()

        #expect(client.rects(forCharacterRange: NSRange(location: 0, length: 6))?.isEmpty == false)
        #expect(!client.visibleCharacterRanges.isEmpty)
    }

    @Test("The find indicator gets the match's text drawn, not a blank copy of the view")
    func findIndicatorDrawsTheMatch() throws {
        let (window, editor, client) = try client("SELECT id FROM orders")
        defer { window.orderOut(nil) }
        _ = editor.textView.layoutManager.layoutLines()
        let match = NSRange(location: 15, length: 6)
        let rect = try #require(editor.textView.layoutManager.rectsFor(range: match).first)

        #expect(try inkedPixels(drawing: match, in: rect, client: client, view: editor.textView) > 0)
        #expect(try inkedPixels(drawing: NSRange(location: 15, length: 0), in: rect, client: client, view: editor.textView) == 0)
    }

    private func inkedPixels(drawing range: NSRange, in rect: NSRect, client: EditorTextFinderClient, view: NSView) throws -> Int {
        let rep = try #require(NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: Int(rect.width.rounded(.up)),
            pixelsHigh: Int(rect.height.rounded(.up)),
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ))
        let context = try #require(NSGraphicsContext(bitmapImageRep: rep))
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = context
        // The content view is flipped; the bitmap is not.
        context.cgContext.translateBy(x: 0, y: rect.height)
        context.cgContext.scaleBy(x: 1, y: -1)
        context.cgContext.translateBy(x: -rect.minX, y: -rect.minY)
        client.drawCharacters(in: range, forContentView: view)
        NSGraphicsContext.restoreGraphicsState()

        var inked = 0
        for x in 0..<rep.pixelsWide {
            for y in 0..<rep.pixelsHigh where (rep.colorAt(x: x, y: y)?.alphaComponent ?? 0) > 0 {
                inked += 1
            }
        }
        return inked
    }
}
