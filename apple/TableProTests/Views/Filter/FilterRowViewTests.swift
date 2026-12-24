//
//  FilterRowViewTests.swift
//  TableProTests
//
//  A data file row's first popup picks a column or Any Column, and both show one text: the switch
//  rebuilds the row's controls, so the text has to survive in the model the new field is seeded from.
//

import AppKit
import SwiftUI
@testable import TablePro
import Testing

@MainActor
private final class FilterRowHost {
    var filter: TableFilter
    let window: NSWindow
    private let hosting: NSHostingView<AnyView>

    init(_ filter: TableFilter) {
        self.filter = filter
        hosting = NSHostingView(rootView: AnyView(EmptyView()))
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 520, height: 80),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        render()
    }

    // The panel re-renders its rows whenever the state changes; a test does it by hand.
    func render() {
        let binding = Binding(get: { self.filter }, set: { self.filter = $0 })
        hosting.rootView = AnyView(
            FilterRowView(
                filter: binding,
                columnMenu: FilterColumnMenu.build(columns: ["id", "name", "email"], fieldPaths: [], order: .table),
                completions: [],
                offersAnyColumn: true,
                onAdd: {},
                onDuplicate: {},
                onRemove: {},
                onApplyAlone: {},
                onApplyChecked: {},
                onSubmit: {},
                onCancel: {},
                isReorderEnabled: false,
                canMoveUp: false,
                canMoveDown: false,
                onMoveUp: {},
                onMoveDown: {},
                onDropFilter: { _ in },
                focusedFilterId: .constant(nil)
            )
            .frame(width: 520)
        )
        hosting.layoutSubtreeIfNeeded()
    }

    var valueField: NSTextField? {
        Self.editableFields(in: hosting).first
    }

    func type(_ text: String) throws {
        let field = try #require(valueField)
        field.stringValue = text
        field.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: field))
    }

    private static func editableFields(in view: NSView) -> [NSTextField] {
        let own = (view as? NSTextField).map { $0.isEditable ? [$0] : [] } ?? []
        return own + view.subviews.flatMap(editableFields(in:))
    }
}

@MainActor
struct FilterRowViewTests {
    @Test("A menu that lists the rows names each one by its condition, on one short line")
    func menuTitles() {
        let anyColumn = String(localized: "Any Column")
        let and = String(localized: "and")
        #expect(FilterRowView.menuTitle(for: TableFilter(columnName: "status", value: "paid"))
            == "status \(FilterOperator.equal.displayName) paid")
        #expect(FilterRowView.menuTitle(for: TableFilter(columnName: "email", filterOperator: .isNull, value: "left over"))
            == "email \(FilterOperator.isNull.displayName)")
        #expect(FilterRowView.menuTitle(for: TableFilter(columnName: "id", filterOperator: .between, value: "1", secondValue: "5"))
            == "id \(FilterOperator.between.displayName) 1 \(and) 5")
        #expect(FilterRowView.menuTitle(for: TableFilter.anyColumnSearch("two\nlines"))
            == "\(anyColumn) \(FilterOperator.contains.displayName) two lines")
        #expect(FilterRowView.menuTitle(for: TableFilter(columnName: "note", value: String(repeating: "a", count: 60)))
            == "note \(FilterOperator.equal.displayName) \(String(repeating: "a", count: 40))\u{2026}")
    }

    @Test("Text typed under Any Column is in the value field after picking a column")
    func searchTextFollowsTheSwitchToAColumn() throws {
        let host = FilterRowHost(TableFilter.anyColumnSearch(""))
        defer { host.window.orderOut(nil) }

        try host.type("paris")
        #expect(host.filter.value == "paris")

        host.filter = host.filter.selectingColumn("name")
        host.render()

        #expect(!host.filter.matchesAnyColumn)
        #expect(host.valueField?.stringValue == "paris")
    }

    @Test("A value typed under a column is searched over every column after picking Any Column")
    func valueFollowsTheSwitchToAnyColumn() throws {
        let host = FilterRowHost(TableFilter(columnName: "email", filterOperator: .startsWith))
        defer { host.window.orderOut(nil) }

        try host.type("gmail")
        host.filter = host.filter.selectingAnyColumn()
        host.render()

        #expect(host.filter.matchesAnyColumn)
        #expect(host.filter.filterOperator == .contains)
        #expect(host.valueField?.stringValue == "gmail")
    }
}
