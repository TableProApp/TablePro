//
//  PhpSerializedFieldViewTests.swift
//  TableProTests
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProTestSupport
import Testing

@MainActor
struct PhpSerializedFieldViewTests {
    private static let value = #"a:3:{s:4:"name";s:6:"Widget";s:5:"price";d:9.5;s:4:"tags";a:2:{i:0;s:3:"new";i:1;s:4:"sale";}}"#

    private func outline(in view: NSView) -> NSOutlineView? {
        if let outline = view as? NSOutlineView { return outline }
        for subview in view.subviews {
            if let found = outline(in: subview) { return found }
        }
        return nil
    }

    // In the inspector the field sits in a vertical scroll, which offers it no height of its own.
    @Test("The tree gets room for rows under the view switch and the filter")
    func treeHasRoomForRows() async throws {
        let context = FieldEditorContext(
            columnName: "php_data_\(UUID().uuidString)",
            columnType: .text(rawType: "TEXT"),
            isLongText: true,
            value: .constant(Self.value),
            originalValue: Self.value,
            valueState: .value(Self.value),
            isReadOnly: false,
            documentID: UUID()
        )
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 300, height: 600),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = NSHostingView(rootView: ScrollView { PhpSerializedFieldView(context: context) })
        defer { window.orderOut(nil) }

        var found: NSOutlineView?
        try await waitUntil {
            window.layoutIfNeeded()
            found = window.contentView.flatMap { outline(in: $0) }
            return found != nil
        }
        let tree = try #require(found)
        let scroll = try #require(tree.enclosingScrollView)

        #expect(scroll.frame.height >= 4 * max(tree.rowHeight, 17))
    }
}
