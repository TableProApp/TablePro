//
//  DataGridMountTests.swift
//  TableProTests
//

import AppKit
import Combine
import SwiftUI
@testable import TablePro
import TableProPluginKit
import TableProTestSupport
import Testing

@MainActor
private final class CountRecorder {
    var counts: [Int] = []
    func append(_ count: Int) { counts.append(count) }
}

// A second controller over a model that already has an owner, the way a tab switch remounts its grid.
@MainActor
private final class Remount {
    let controller: DataGridViewController
    let window: GridTestWindow

    init(_ model: DataGridModel, size: NSSize = NSSize(width: 600, height: 300)) {
        controller = DataGridViewController(model: model)
        window = GridTestWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        let content = NSView(frame: NSRect(origin: .zero, size: size))
        window.contentView = content
        controller.view.frame = content.bounds
        content.addSubview(controller.view)
        layout()
    }

    func layout() {
        window.contentView?.layoutSubtreeIfNeeded()
        controller.container.layoutSubtreeIfNeeded()
        for pane in controller.panes {
            pane.scrollView.layoutSubtreeIfNeeded()
            pane.tableView.layoutSubtreeIfNeeded()
        }
    }

    func close() {
        controller.dismantle()
        window.orderOut(nil)
    }
}

@MainActor
struct DataGridMountTests {
    private static func rows(_ values: [String]) -> TableRows {
        TableRows.from(
            queryRows: values.map { [PluginCellValue.text($0)] },
            columns: ["name"],
            columnTypes: [.text(rawType: nil)]
        )
    }

    private static func numbered(_ count: Int) -> TableRows {
        rows((0..<count).map { "row \($0)" })
    }

    private func text(atRow row: Int, of model: DataGridModel, through controller: DataGridViewController) throws -> String {
        let rowModel = try #require(model.row(at: row))
        let column = try #require(model.columns.column(at: 0))
        return controller.presenter.displayText(
            of: rowModel,
            dataIndex: column.dataIndex,
            type: column.type,
            formats: model.store.displayFormats,
            databaseType: model.configuration.traits.databaseType,
            columnCount: model.rows.columns.count
        )
    }

    private func scroll(_ table: NSTableView, toRow row: Int, inset: CGFloat) {
        table.scroll(NSPoint(x: 0, y: table.rect(ofRow: row).minY - inset))
    }

    // MARK: - Formatted text across a remount

    @Test("A remount reuses the formatted text the previous mount produced")
    func remountReusesFormattedText() throws {
        let grid = HostedDataGrid(rows: Self.rows(["A"]))
        #expect(try text(atRow: 0, of: grid.model, through: grid.controller) == "A")
        grid.close()
        _ = grid.owner.tableRows.edit(row: 0, column: 0, value: .text("B"))

        let remount = Remount(grid.model)
        defer { remount.close() }

        #expect(try text(atRow: 0, of: grid.model, through: remount.controller) == "A")
        grid.model.reloadRows()
        #expect(try text(atRow: 0, of: grid.model, through: remount.controller) == "B")
    }

    @Test("A remount with a display format applied still reuses the formatted text")
    func remountWithDisplayFormatReusesText() throws {
        let grid = HostedDataGrid(rows: Self.rows(["A"])) { _, model in
            model.store.displayFormats = [.raw]
        }
        #expect(try text(atRow: 0, of: grid.model, through: grid.controller) == "A")
        grid.close()
        _ = grid.owner.tableRows.edit(row: 0, column: 0, value: .text("B"))

        let remount = Remount(grid.model)
        defer { remount.close() }

        #expect(try text(atRow: 0, of: grid.model, through: remount.controller) == "A")
    }

    @Test("Another model over the same rows formats them afresh")
    func separateModelsShareNoText() throws {
        let first = HostedDataGrid(rows: Self.rows(["A"]))
        defer { first.close() }
        #expect(try text(atRow: 0, of: first.model, through: first.controller) == "A")

        let second = HostedDataGrid(rows: Self.rows(["B"]))
        defer { second.close() }

        #expect(try text(atRow: 0, of: second.model, through: second.controller) == "B")
    }

    // MARK: - Viewport across a remount

    @Test("The rows the reader was looking at come back on a remount, and only once")
    func viewportSurvivesARemount() async throws {
        let grid = HostedDataGrid(rows: Self.numbered(1_000))
        scroll(grid.main, toRow: 500, inset: grid.controller.headerInset)
        try #require(grid.controller.viewportSample()?.row == 500)
        grid.close()

        let anchor = try #require(grid.model.store.viewportAnchor)
        #expect(anchor.firstVisibleRow == .existing(500))

        let remount = Remount(grid.model)
        defer { remount.close() }
        try await waitUntil {
            remount.layout()
            return remount.controller.viewportSample()?.row == 500
        }
        #expect(grid.model.store.viewportAnchor == nil)
    }

    // MARK: - Teardown

    @Test("Unmounting detaches the grid, so later changes leave its tables alone")
    func unmountDetachesTheModel() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        #expect(grid.model.isMounted)

        grid.close()
        grid.owner.tableRows = Self.numbered(2)
        grid.model.reloadRows()

        #expect(!grid.model.isMounted)
        #expect(grid.main.numberOfRows == 5)
    }

    @Test("Unmounting takes the scroll observers off, so the panes stop moving in step")
    func unmountStopsScrollSync() async throws {
        let grid = HostedDataGrid(rows: Self.numbered(300))
        let mainClip = grid.mainScrollView.contentView
        let frozenClip = grid.frozenScrollView.contentView
        mainClip.setBoundsOrigin(NSPoint(x: 0, y: 400))
        try await waitUntil { frozenClip.bounds.origin.y == 400 }

        grid.close()
        mainClip.setBoundsOrigin(NSPoint(x: 0, y: 900))

        #expect(mainClip.bounds.origin.y != frozenClip.bounds.origin.y)
    }

    @Test("A newer mount of the same model survives the older mount going")
    func newerMountSurvivesOlderTeardown() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        let newer = Remount(grid.model)
        #expect(grid.model.mountedView === newer.controller)

        grid.close()

        #expect(grid.model.mountedView === newer.controller)
        #expect(grid.model.store.viewportAnchor == nil)

        newer.close()
        #expect(!grid.model.isMounted)
    }

    @Test("Unmounting twice is harmless")
    func unmountIsIdempotent() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)

        grid.close()
        grid.controller.dismantle()

        #expect(!grid.model.isMounted)
    }

    @Test("A grid handed another model moves to it instead of rebuilding")
    func adoptMovesToTheNewModel() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        defer { grid.close() }
        let otherOwner = GridTestOwner(Self.numbered(2))
        let other = DataGridModel()
        other.dataSource = otherOwner
        other.actions = otherOwner
        other.reloadRows()

        grid.controller.adopt(other)

        #expect(!grid.model.isMounted)
        #expect(other.mountedView === grid.controller)
        #expect(grid.main.numberOfRows == 2)
        #expect(grid.frozen.numberOfRows == 2)
        #expect(grid.tableColumn(named: "id") == nil)
        #expect(grid.tableColumn(named: "name") != nil)
    }

    // MARK: - Adopt across tabs

    @Test("Adopting another model dismisses an open value filter, whose Apply would resolve against the new model")
    func adoptDismissesValueFilterPopover() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        defer { grid.close() }
        let popover = EditingCloseCountingPopover()
        grid.controller.menuState.valueFilterPopover = popover

        let otherOwner = GridTestOwner(Self.numbered(2))
        let other = DataGridModel()
        other.dataSource = otherOwner
        other.actions = otherOwner
        other.reloadRows()
        grid.controller.adopt(other)

        #expect(popover.closeCount == 1)
        #expect(grid.controller.menuState.valueFilterPopover == nil)
    }

    // Every sheet, file-panel or deferred callback on the reused controller captures this epoch and drops on mismatch.
    @Test("adopt() bumps the adoption epoch, so a callback from the outgoing model reads as stale")
    func adoptBumpsTheAdoptionEpoch() {
        let grid = HostedDataGrid(rows: GridFixtureRows.people)
        defer { grid.close() }
        let epoch = grid.controller.adoptionEpoch
        #expect(grid.controller.isCurrentAdoption(epoch))

        let otherOwner = GridTestOwner(Self.numbered(2))
        let other = DataGridModel()
        other.dataSource = otherOwner
        other.actions = otherOwner
        other.reloadRows()
        grid.controller.adopt(other)

        #expect(!grid.controller.isCurrentAdoption(epoch))
        #expect(grid.controller.isCurrentAdoption(grid.controller.adoptionEpoch))
    }

    private static func numericModel(_ values: [Int], sharing summary: SelectionSummaryState) -> (DataGridModel, GridTestOwner) {
        let owner = GridTestOwner(TableRows.from(
            queryRows: values.map { [PluginCellValue.text(String($0))] },
            columns: ["n"],
            columnTypes: [.integer(rawType: "INT")]
        ))
        let model = DataGridModel(selectionSummary: summary)
        model.dataSource = owner
        model.actions = owner
        owner.model = model
        model.reloadRows()
        return (model, owner)
    }

    private static func columnSelection(rows: ClosedRange<Int>) -> GridSelection {
        .single(
            GridRect(rows: rows, columns: 0...0),
            anchor: GridCoord(row: rows.lowerBound, displayColumn: 0),
            active: GridCoord(row: rows.upperBound, displayColumn: 0)
        )
    }

    @Test("Adopting another model recomputes the summary the tabs share, for the new model's selection")
    func adoptRecomputesSharedSelectionSummary() async throws {
        let summary = SelectionSummaryState()
        // The model holds its owner weakly, so the test keeps both until the end.
        let (modelA, ownerA) = Self.numericModel([1, 2, 3], sharing: summary)
        let (modelB, ownerB) = Self.numericModel([4, 5, 6], sharing: summary)
        modelB.setSelection(Self.columnSelection(rows: 0...1))

        let remount = Remount(modelA)
        defer { remount.close() }
        let tracker = remount.controller.selectionSummaryTracker
        try await waitUntil { tracker.state === summary }
        modelA.setSelection(Self.columnSelection(rows: 0...2))
        await tracker.pendingTask?.value
        #expect(summary.summary?.valueCount == 3)

        remount.controller.adopt(modelB)
        await tracker.pendingTask?.value
        #expect(summary.summary?.valueCount == 2)
        withExtendedLifetime((ownerA, ownerB)) {}
    }

    // The status bar subscribes here instead of observing the whole model; it shows the selected and displayed row
    // counts, not editability.
    @Test("statusCountRevisions fires on a selection or display change, not on an editability change")
    func statusCountRevisionsIgnoreEditability() {
        // The model holds its owner weakly, so the test keeps it until the end.
        let (model, owner) = Self.numericModel([1, 2, 3], sharing: SelectionSummaryState())
        defer { withExtendedLifetime(owner) {} }
        var count = 0
        let cancellable = model.statusCountRevisions.sink { _ in count += 1 }
        defer { cancellable.cancel() }
        count = 0

        model.setSelection(Self.columnSelection(rows: 0...1))
        let afterSelection = count
        model.reloadRows()
        let afterDisplay = count
        var configuration = model.configuration
        configuration.isEditable.toggle()
        model.configuration = configuration
        let afterEditability = count

        #expect(afterSelection > 0)
        #expect(afterDisplay > afterSelection)
        #expect(afterEditability == afterDisplay)
    }

    @Test("The status-bar reader re-renders its selected-row count when the selection changes")
    func statusBarReaderRefreshesSelectedCount() async throws {
        let (model, owner) = Self.numericModel([1, 2, 3], sharing: SelectionSummaryState())
        defer { withExtendedLifetime(owner) {} }
        let recorder = CountRecorder()
        let host = NSHostingView(rootView: StatusBarModelReader(model: model) { count in
            let _ = recorder.append(count)
            Color.clear
        })
        host.frame = NSRect(x: 0, y: 0, width: 200, height: 40)
        let window = GridTestWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.orderOut(nil) }

        try await waitUntil { host.layoutSubtreeIfNeeded(); return !recorder.counts.isEmpty }
        model.setSelection(Self.columnSelection(rows: 0...2))
        try await waitUntil { host.layoutSubtreeIfNeeded(); return recorder.counts.last == 3 }
        model.setSelection(Self.columnSelection(rows: 0...0))
        try await waitUntil { host.layoutSubtreeIfNeeded(); return recorder.counts.last == 1 }
    }

    @Test("A status-bar reader keyed to the model follows a switch to another tab's model")
    func statusBarReaderFollowsModelSwitch() async throws {
        let (first, ownerA) = Self.numericModel([1, 2, 3], sharing: SelectionSummaryState())
        let (second, ownerB) = Self.numericModel([4, 5, 6, 7], sharing: SelectionSummaryState())
        defer { withExtendedLifetime((ownerA, ownerB)) {} }
        let recorder = CountRecorder()
        func reader(_ model: DataGridModel) -> AnyView {
            AnyView(StatusBarModelReader(model: model) { count in
                let _ = recorder.append(count)
                Color.clear
            }
            .id(ObjectIdentifier(model)))
        }
        let host = NSHostingView(rootView: reader(first))
        host.frame = NSRect(x: 0, y: 0, width: 200, height: 40)
        let window = GridTestWindow(contentRect: host.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.orderOut(nil) }

        first.setSelection(Self.columnSelection(rows: 0...2))
        try await waitUntil { host.layoutSubtreeIfNeeded(); return recorder.counts.last == 3 }

        host.rootView = reader(second)
        second.setSelection(Self.columnSelection(rows: 0...1))
        try await waitUntil { host.layoutSubtreeIfNeeded(); return recorder.counts.last == 2 }
    }

    @Test("Taking the grid view out of SwiftUI unmounts it from its model")
    func swiftUIRemovalUnmounts() async throws {
        let owner = GridTestOwner(GridFixtureRows.people)
        let model = DataGridModel()
        model.dataSource = owner
        model.actions = owner
        model.reloadRows()
        let host = NSHostingView(rootView: AnyView(DataGridView(model: model)))
        host.frame = NSRect(x: 0, y: 0, width: 600, height: 300)
        let window = GridTestWindow(
            contentRect: host.frame,
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        defer { window.orderOut(nil) }

        try await waitUntil {
            host.layoutSubtreeIfNeeded()
            return model.isMounted
        }

        host.rootView = AnyView(Color.clear)

        try await waitUntil {
            host.layoutSubtreeIfNeeded()
            return !model.isMounted
        }
    }
}
