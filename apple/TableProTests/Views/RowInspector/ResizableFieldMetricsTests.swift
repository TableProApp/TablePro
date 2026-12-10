import AppKit
import Testing

@testable import TablePro

@MainActor
struct ResizableFieldMetricsTests {
    private let font = NSFont.monospacedSystemFont(ofSize: 12, weight: .regular)

    @Test func aOneLineValueGetsAOneLineField() {
        let height = ResizableFieldMetrics.fittedHeight(
            for: "Berlin store", font: font, width: 260, range: ResizableFieldMetrics.textHeightRange
        )
        let lineHeight = Double(NSLayoutManager().defaultLineHeight(for: font))
        #expect(height < lineHeight * 2 + Double(ResizableFieldMetrics.verticalChrome))
        #expect(height >= ResizableFieldMetrics.textHeightRange.lowerBound)
    }

    @Test func aValueGrowsWithItsLinesUpToTheCap() {
        let range = ResizableFieldMetrics.textHeightRange
        let three = ResizableFieldMetrics.fittedHeight(for: "a\nb\nc", font: font, width: 260, range: range)
        let one = ResizableFieldMetrics.fittedHeight(for: "a", font: font, width: 260, range: range)
        #expect(three > one)
        let long = String(repeating: "line\n", count: 400)
        #expect(ResizableFieldMetrics.fittedHeight(for: long, font: font, width: 260, range: range) == range.upperBound)
    }

    @Test func aLongLineWrapsAtThePaneWidth() {
        let range = ResizableFieldMetrics.textHeightRange
        let text = String(repeating: "word ", count: 40)
        let narrow = ResizableFieldMetrics.fittedHeight(for: text, font: font, width: 200, range: range)
        let wide = ResizableFieldMetrics.fittedHeight(for: text, font: font, width: 2_000, range: range)
        #expect(narrow > wide)
    }

    @Test func beforeTheWidthIsKnownLinesAreCountedByBreaks() {
        let range = ResizableFieldMetrics.jsonHeightRange
        let height = ResizableFieldMetrics.fittedHeight(for: "{\n  \"a\": 1\n}", font: font, width: 0, range: range)
        #expect(range.contains(height))
    }

    @Test func clampHoldsTheBounds() {
        #expect(ResizableFieldMetrics.clamp(10, to: 28...220) == 28)
        #expect(ResizableFieldMetrics.clamp(500, to: 28...220) == 220)
        #expect(ResizableFieldMetrics.clamp(100, to: 28...220) == 100)
    }

    @Test func defaultsSitInTheirRanges() {
        #expect(ResizableFieldMetrics.phpHeightRange.contains(ResizableFieldMetrics.defaultPhpHeight))
        #expect(ResizableFieldMetrics.geometryHeightRange.contains(ResizableFieldMetrics.defaultGeometryHeight))
    }
}
