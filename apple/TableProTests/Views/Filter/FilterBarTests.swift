//
//  FilterBarTests.swift
//  TableProTests
//
//  The bar shows one mode at a time: the conditions as rows, or the clause as one field.
//

import AppKit
import SwiftUI
@testable import TablePro
import TableProTestSupport
import TableProUIModels
import Testing

@MainActor
struct FilterBarTests {
    private static let condition = TableFilter(columnName: "name", filterOperator: .equal, value: "Ada")
    private static let longClause =
        "status = 'active' AND created_at >= '2024-01-01' AND (owner_id IN (1, 2, 3) OR team = 'core')"

    private func bar(_ state: TabFilterState) -> some View {
        bar(.constant(state))
    }

    private func bar(_ state: Binding<TabFilterState>) -> some View {
        FilterBar(
            state: state,
            configuration: FilterBarConfiguration(
                columns: ["id", "name"],
                primaryKeyColumn: "id",
                modes: FilterBarModes(offersRawClause: true, usesKeyPattern: false),
                rawClauseKeyword: "WHERE",
                caseMatching: .inMemory,
                sqlPreview: nil,
                presetStore: nil
            ),
            actions: DataFileController()
        )
    }

    private func state(mode: FilterBarMode, clause: String) -> TabFilterState {
        var state = TabFilterState(isVisible: true)
        state.filters = [Self.condition, .rawCondition(clause)]
        state.mode = mode
        return state
    }

    @Test("Conditions mode lists the conditions and never the clause")
    func conditionsHideTheClause() {
        let fields = editableFields(in: bar(state(mode: .conditions, clause: "id > 1")), width: 700)
        #expect(fields.map(\.stringValue) == ["Ada"])
    }

    @Test("Clause mode is one field holding the clause, with no condition rows")
    func clauseModeIsOneField() {
        let fields = editableFields(in: bar(state(mode: .raw, clause: "id > 1")), width: 700)
        #expect(fields.map(\.stringValue) == ["id > 1"])
        #expect(fields.first?.font?.fontDescriptor.symbolicTraits.contains(.monoSpace) == true)
    }

    @Test("A long clause wraps onto more lines instead of hiding past the first")
    func longClauseWraps() throws {
        let field = try #require(editableFields(in: bar(state(mode: .raw, clause: Self.longClause)), width: 640).first)
        let height = field.frame.height
        #expect(height > FilterValueTextField.singleLineHeight(for: .small) + 1, "clause field is \(height)pt tall")
    }

    // The pick wrote the mode, then read the bar back for its first row and got the value from before the write.
    @Test("Picking Conditions on a bar holding only its clause gives it a row to type in")
    func pickingConditionsAddsARow() async throws {
        let store = StateStore(state(mode: .raw, clause: "id > 1"))
        store.state.filters.removeAll { !$0.isRawSQL }
        let host = NSHostingView(rootView: AnyView(bar(store.binding).frame(width: 700)))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 160), styleMask: [.borderless],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        defer { window.orderOut(nil) }

        let picker = try #require(segmentedControls(in: host).first { $0.label(forSegment: 0) == "Conditions" })
        picker.selectedSegment = 0
        picker.sendAction(picker.action, to: picker.target)

        try await waitUntil { store.state.mode == .conditions && store.state.conditionRows.count == 1 }
        #expect(store.state.rawClause?.value == "id > 1")
    }

    private final class StateStore {
        var state: TabFilterState

        init(_ state: TabFilterState) {
            self.state = state
        }

        var binding: Binding<TabFilterState> {
            Binding(get: { self.state }, set: { self.state = $0 })
        }
    }

    private func segmentedControls(in view: NSView) -> [NSSegmentedControl] {
        let own = (view as? NSSegmentedControl).map { [$0] } ?? []
        return own + view.subviews.flatMap(segmentedControls(in:))
    }

    private func editableFields(in content: some View, width: CGFloat) -> [NSTextField] {
        let host = NSHostingView(rootView: AnyView(content.frame(width: width)))
        host.sizingOptions = []
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 160),
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        defer { window.orderOut(nil) }
        return fields(in: host)
    }

    private func fields(in view: NSView) -> [NSTextField] {
        let own = (view as? NSTextField).map { $0.isEditable ? [$0] : [] } ?? []
        return own + view.subviews.flatMap(fields(in:))
    }
}
