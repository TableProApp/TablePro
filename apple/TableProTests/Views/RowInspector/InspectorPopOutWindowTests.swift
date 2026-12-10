//
//  InspectorPopOutWindowTests.swift
//  TableProTests
//
//  Open in Window on a geometry field opens the window of the segment it shows: the map window on Map, and on Text
//  the window that segment's editor would: GeoJSON in the JSON window, WKT in the text window.
//

import Foundation
@testable import TablePro
import Testing

struct InspectorPopOutWindowTests {
    private func geometry(_ editor: GeometryTextEditor, _ source: GeometryFieldSource) -> FieldEditorKind {
        .geometry(GeometryFieldDescriptor(textEditor: editor, source: source))
    }

    @Test("GeoJSON opens in the JSON window, from either kind of column")
    func geoJSONOpensAsJSON() {
        #expect(InspectorPopOutWindow.resolve(for: geometry(.json, .jsonColumn)) == .json)
        #expect(InspectorPopOutWindow.resolve(for: geometry(.json, .spatialColumn)) == .json)
    }

    @Test("WKT opens in the text window")
    func wktOpensAsText() {
        #expect(InspectorPopOutWindow.resolve(for: geometry(.multiLine, .spatialColumn)) == .text)
    }

    @Test("The kinds that had a window keep it")
    func otherKindsAreUnchanged() {
        #expect(InspectorPopOutWindow.resolve(for: .json) == .json)
        #expect(InspectorPopOutWindow.resolve(for: .phpSerialized) == .php)
        #expect(InspectorPopOutWindow.resolve(for: .binaryValue(.protobuf)) == .binary(.protobuf))
        #expect(InspectorPopOutWindow.resolve(for: .multiLine) == .text)
        #expect(InspectorPopOutWindow.resolve(for: .singleLine) == .text)
    }

    @Test("A geometry field showing its map opens the map window")
    func mapOpensTheMapWindow() {
        #expect(InspectorPopOutWindow.resolve(for: geometry(.multiLine, .spatialColumn), geometryShowsMap: true) == .map(.spatialColumn))
        #expect(InspectorPopOutWindow.resolve(for: geometry(.json, .jsonColumn), geometryShowsMap: true) == .map(.jsonColumn))
    }

    @Test("An image field opens the image window, not the text one")
    func imageOpensTheImageWindow() {
        #expect(InspectorPopOutWindow.resolve(for: .image(.svg)) == .image(.svg))
    }

    @Test("Open in Window is offered only for the kinds a window shows")
    func windowKinds() {
        #expect(FieldEditorContent.opensWindow(kind: .json))
        #expect(FieldEditorContent.opensWindow(kind: .multiLine))
        #expect(FieldEditorContent.opensWindow(kind: .image(.svg)))
        #expect(!FieldEditorContent.opensWindow(kind: .singleLine))
        #expect(!FieldEditorContent.opensWindow(kind: .boolean))
    }

    @Test("A geometry stored as bytes never opens the text window, which would write it back as text")
    func binaryGeometryOpensTheMap() {
        #expect(InspectorPopOutWindow.resolve(for: geometry(.hex, .spatialColumn)) == .map(.spatialColumn))
    }
}
