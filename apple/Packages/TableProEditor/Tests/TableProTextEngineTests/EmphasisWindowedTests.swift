import AppKit
import Foundation
@testable import TableProTextEngine
import Testing

/// A windowed emphasis group builds a layer only for the matches that are laid out, and keeps them off the per-layout
/// walk. A search can leave tens of thousands of matches; this is what keeps showing them a per-viewport cost.
@Suite
@MainActor
struct EmphasisWindowedTests {
    private let visibleRect = CGRect(x: 0, y: 0, width: 600, height: 300)

    @Test
    func onlyTheMatchesInTheViewportGetLayers() throws {
        let textView = makeScrolledTextView(string: numberedLines(600))
        let manager = try #require(textView.emphasisManager)
        let emphases = matchEmphases(of: "line", in: textView)
        #expect(emphases.count == 600)

        manager.setWindowedEmphases(emphases, for: "find")

        let built = manager.windowedLayerCount(for: "find")
        #expect(built > 0)
        #expect(built < 200) // a viewport's worth, not all 600
        let shapeLayers = textView.layer?.sublayers?.compactMap { $0 as? CAShapeLayer }.count ?? 0
        #expect(shapeLayers == built)
    }

    // A single logical line wrapped across many screens must still window to the fragments on screen, not build a
    // layer for every match on the line. Windowing by whole logical lines would put all of them in the window.
    @Test
    func aLongWrappedLineStillWindowsItsMatches() throws {
        let line = Array(repeating: "match", count: 2_000).joined(separator: " ")
        let textView = makeWrappedTextView(string: line)
        let manager = try #require(textView.emphasisManager)
        let emphases = matchEmphases(of: "match", in: textView)
        #expect(emphases.count == 2_000)

        manager.setWindowedEmphases(emphases, for: "find")

        let built = manager.windowedLayerCount(for: "find")
        #expect(built > 0)
        #expect(built < emphases.count) // a viewport's fragments, not the whole wrapped line
    }

    @Test
    func aLayoutPassThatChangesNothingMeasuresNoMatch() throws {
        let textView = makeScrolledTextView(string: numberedLines(600))
        let manager = try #require(textView.emphasisManager)
        manager.setWindowedEmphases(matchEmphases(of: "line", in: textView), for: "find")
        let built = manager.windowedLayerCount(for: "find")
        manager.geometryUpdateCount = 0

        for _ in 0..<5 {
            textView.layoutManager.layoutLines(in: visibleRect)
            redraw(textView)
        }

        #expect(manager.geometryUpdateCount == 0)
        #expect(manager.windowedLayerCount(for: "find") == built)
    }

    @Test
    func theActiveMatchIsSelectedAndScrolledIntoView() throws {
        let textView = makeScrolledTextView(string: numberedLines(600))
        let manager = try #require(textView.emphasisManager)
        var emphases = matchEmphases(of: "line", in: textView)
        let activeRange = emphases[400].range
        emphases = emphases.enumerated().map { index, emphasis in
            Emphasis(range: emphasis.range, style: .standard, inactive: index != 400, selectInDocument: index == 400)
        }

        manager.setWindowedEmphases(emphases, for: "find")

        #expect(textView.selectionManager.textSelections.map(\.range) == [activeRange])
        #expect(manager.windowedLayerCount(for: "find") > 0)
    }

    @Test
    func removingTheGroupTakesEveryLayer() throws {
        let textView = makeScrolledTextView(string: numberedLines(200))
        let manager = try #require(textView.emphasisManager)
        manager.setWindowedEmphases(matchEmphases(of: "line", in: textView), for: "find")
        #expect(manager.windowedLayerCount(for: "find") > 0)

        manager.removeEmphases(for: "find")

        #expect(manager.windowedLayerCount(for: "find") == 0)
        #expect((textView.layer?.sublayers?.compactMap { $0 as? CAShapeLayer }.count ?? 0) == 0)
    }

    // MARK: - Helpers

    private func matchEmphases(of term: String, in textView: TextView) -> [Emphasis] {
        let string = textView.string as NSString
        var ranges: [NSRange] = []
        var searchStart = 0
        while searchStart < string.length {
            let found = string.range(of: term, options: [], range: NSRange(location: searchStart, length: string.length - searchStart))
            guard found.location != NSNotFound else { break }
            ranges.append(found)
            searchStart = NSMaxRange(found)
        }
        return ranges.enumerated().map { index, range in
            Emphasis(range: range, style: .standard, inactive: index != 0, selectInDocument: index == 0)
        }
    }

    private func makeScrollView() -> NSScrollView {
        let scrollView = NSScrollView(frame: visibleRect)
        scrollView.scrollerStyle = .overlay
        return scrollView
    }

    private func makeScrolledTextView(string: String) -> TextView {
        makeTextView(string: string, wrapLines: false)
    }

    private func makeWrappedTextView(string: String) -> TextView {
        makeTextView(string: string, wrapLines: true)
    }

    private func makeTextView(string: String, wrapLines: Bool) -> TextView {
        let scrollView = makeScrollView()
        let textView = TextView(string: string, wrapLines: wrapLines)
        scrollView.documentView = textView
        scrollView.tile()
        for _ in 0..<3 {
            textView.updateFrameIfNeeded()
            textView.layoutManager.layoutLines()
        }
        return textView
    }

    private func redraw(_ textView: TextView) {
        guard let representation = textView.bitmapImageRepForCachingDisplay(in: visibleRect) else { return }
        textView.cacheDisplay(in: visibleRect, to: representation)
    }

    private func numberedLines(_ count: Int) -> String {
        (1...count).map { "line \($0)" }.joined(separator: "\n")
    }
}
