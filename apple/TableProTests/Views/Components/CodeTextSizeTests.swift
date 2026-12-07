//
//  CodeTextSizeTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import Testing

@MainActor
struct CodeTextSizeTests {
    @Test("Zoom moves the code size one point inside its range")
    func zoomStepsOnePoint() {
        #expect(CodeTextSize.zoomed(13, by: 1) == 14)
        #expect(CodeTextSize.zoomed(13, by: -1) == 12)
    }

    @Test("At either end of the range there is nothing to zoom, so the menu item dims")
    func zoomStopsAtTheEnds() {
        #expect(CodeTextSize.zoomed(CodeTextSize.range.upperBound, by: 1) == nil)
        #expect(CodeTextSize.zoomed(CodeTextSize.range.lowerBound, by: -1) == nil)
    }

    @Test("A size stored outside the range comes back inside it")
    func zoomClampsAStoredSize() {
        #expect(CodeTextSize.zoomed(40, by: 1) == CodeTextSize.range.upperBound)
        #expect(CodeTextSize.zoomed(2, by: -1) == CodeTextSize.range.lowerBound)
    }

    @Test("A zoom view validates and applies through the size it was handed")
    func zoomViewAppliesTheSize() {
        var size = 13.0
        let view = CodeTextZoomView()
        view.zoomedSize = { CodeTextSize.zoomed(size, by: $0) }
        view.applySize = { size = $0 }

        view.zoomIn(nil)
        view.zoomIn(nil)
        view.zoomOut(nil)

        #expect(size == 14)
        let zoomIn = NSMenuItem(title: "Zoom In", action: #selector(CodeTextZoomView.zoomIn(_:)), keyEquivalent: "")
        #expect(view.validateMenuItem(zoomIn))
        size = CodeTextSize.range.upperBound
        #expect(!view.validateMenuItem(zoomIn))
    }
}
