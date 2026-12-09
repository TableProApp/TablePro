import AppKit
import TableProTestSupport
import Testing

@testable import TablePro

@MainActor
struct TableCommandKeyTests {
    private final class RecordingOutline: SidebarOutlineView {
        var commands: [String] = []

        override func insertNewline(_ sender: Any?) { commands.append("insertNewline") }
        override func deleteBackward(_ sender: Any?) { commands.append("deleteBackward") }
        override func deleteForward(_ sender: Any?) { commands.append("deleteForward") }
    }

    private final class KeyRecordingView: NSView {
        var keyDowns = 0

        override func keyDown(with event: NSEvent) { keyDowns += 1 }
    }

    private final class NewlineAnsweringView: NSView {
        var keyDowns = 0
        var newlines = 0

        override func keyDown(with event: NSEvent) { keyDowns += 1 }
        override func insertNewline(_ sender: Any?) { newlines += 1 }
    }

    private final class RailController: NSViewController {
        var opened = 0

        override func loadView() { view = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)) }
        override func insertNewline(_ sender: Any?) { opened += 1 }
    }

    private final class Rows: NSObject, NSOutlineViewDataSource, NSOutlineViewDelegate, NSTableViewDataSource {
        let count: Int

        init(count: Int = 3) {
            self.count = count
        }

        func outlineView(_ outlineView: NSOutlineView, numberOfChildrenOfItem item: Any?) -> Int {
            item == nil ? count : 0
        }

        func outlineView(_ outlineView: NSOutlineView, child index: Int, ofItem item: Any?) -> Any {
            "row \(index)"
        }

        func outlineView(_ outlineView: NSOutlineView, isItemExpandable item: Any) -> Bool { false }

        func outlineView(_ outlineView: NSOutlineView, viewFor tableColumn: NSTableColumn?, item: Any) -> NSView? {
            NSTableCellView(frame: NSRect(x: 0, y: 0, width: 200, height: 24))
        }

        func numberOfRows(in tableView: NSTableView) -> Int { count }

        func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? {
            "row \(row)"
        }
    }

    private enum Key {
        case returnKey, enter, delete, forwardDelete, down, pageUp, pageDown

        var code: KeyCode {
            switch self {
            case .returnKey: .return
            case .enter: .enter
            case .delete: .delete
            case .forwardDelete: .forwardDelete
            case .down: .downArrow
            case .pageUp: .pageUp
            case .pageDown: .pageDown
            }
        }

        var characters: String {
            switch self {
            case .returnKey: "\r"
            case .enter: "\u{3}"
            case .delete: "\u{7F}"
            case .forwardDelete: "\u{F728}"
            case .down: "\u{F701}"
            case .pageUp: "\u{F72C}"
            case .pageDown: "\u{F72D}"
            }
        }
    }

    enum PagedList: CaseIterable {
        case sidebar, rail, fieldDriven, checkbox, queryPlan, privilegeScope

        @MainActor
        func make() -> NSTableView {
            switch self {
            case .sidebar: SidebarOutlineView()
            case .rail: WorkspaceRailOutlineView(frame: .zero)
            case .fieldDriven: Self.focusable(FieldDrivenTableView())
            case .checkbox: CheckboxOutlineView()
            case .queryPlan: QueryPlanOutline()
            case .privilegeScope: PrivilegeScopeOutline()
            }
        }

        @MainActor
        private static func focusable(_ table: FieldDrivenTableView) -> FieldDrivenTableView {
            table.acceptsFocus = true
            return table
        }
    }

    private func press(_ key: Key, modifiers: NSEvent.ModifierFlags = [], in table: NSTableView) throws {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown,
            location: .zero,
            modifierFlags: modifiers,
            timestamp: 0,
            windowNumber: table.window?.windowNumber ?? 0,
            context: nil,
            characters: key.characters,
            charactersIgnoringModifiers: key.characters,
            isARepeat: false,
            keyCode: key.code.rawValue
        ))
        table.keyDown(with: event)
    }

    private func mount<Table: NSTableView>(_ table: Table, in container: NSView, rows: Rows) -> NSWindow {
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("name"))
        table.addTableColumn(column)
        table.headerView = nil
        if let outline = table as? NSOutlineView {
            outline.outlineTableColumn = column
            outline.dataSource = rows
            outline.delegate = rows
        } else {
            table.dataSource = rows
        }
        let scrollView = NSScrollView(frame: container.bounds)
        scrollView.documentView = table
        container.addSubview(scrollView)
        let window = NSWindow(contentRect: container.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = container
        table.reloadData()
        window.makeFirstResponder(table)
        table.selectRowIndexes(IndexSet(integer: 1), byExtendingSelection: false)
        return window
    }

    @Test("Return and keypad Enter reach insertNewline on the outline")
    func returnRunsInsertNewline() throws {
        let rows = Rows()
        let outline = RecordingOutline()
        let window = mount(outline, in: NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)), rows: rows)

        try press(.returnKey, in: outline)
        try press(.enter, in: outline)

        #expect(outline.commands == ["insertNewline", "insertNewline"])
        _ = window
    }

    @Test("Delete and Forward Delete reach their delete commands")
    func deleteRunsDeleteCommands() throws {
        let rows = Rows()
        let outline = RecordingOutline()
        let window = mount(outline, in: NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)), rows: rows)

        try press(.delete, in: outline)
        try press(.forwardDelete, in: outline)

        #expect(outline.commands == ["deleteBackward", "deleteForward"])
        _ = window
    }

    @Test("A key with a modifier is not turned into a command")
    func modifiedKeysStayKeys() throws {
        let rows = Rows()
        let outline = RecordingOutline()
        let window = mount(outline, in: NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)), rows: rows)

        try press(.delete, modifiers: .shift, in: outline)
        try press(.returnKey, modifiers: .shift, in: outline)

        #expect(outline.commands.isEmpty)
        _ = window
    }

    @Test("An arrow key still moves the selection")
    func arrowMovesSelection() throws {
        let rows = Rows()
        let outline = RecordingOutline()
        let window = mount(outline, in: NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)), rows: rows)

        try press(.down, in: outline)

        #expect(outline.selectedRow == 2)
        #expect(outline.commands.isEmpty)
        _ = window
    }

    @Test("Return nobody answers keeps travelling up, so a default button can take it")
    func unansweredReturnPassesUp() throws {
        let rows = Rows()
        let outline = SidebarOutlineView()
        let container = KeyRecordingView(frame: NSRect(x: 0, y: 0, width: 200, height: 120))
        let window = mount(outline, in: container, rows: rows)

        try press(.returnKey, in: outline)

        #expect(container.keyDowns == 1)
        _ = window
    }

    // AppKit animates a page in an outline, so the clip is read once it settles.
    @Test("Page Down and Page Up scroll the list a page and keep its selection", arguments: PagedList.allCases)
    func pageKeysScroll(_ list: PagedList) async throws {
        let rows = Rows(count: 200)
        let table = list.make()
        let window = mount(table, in: NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 120)), rows: rows)
        let clip = try #require(table.enclosingScrollView?.contentView)
        let start = clip.bounds.origin.y
        let page = clip.bounds.height - (table.enclosingScrollView?.verticalPageScroll ?? 0)

        try press(.pageDown, modifiers: .function, in: table)
        try await waitUntil { clip.bounds.origin.y == start + page }

        #expect(table.selectedRowIndexes == IndexSet(integer: 1))

        try press(.pageUp, modifiers: .function, in: table)
        try await waitUntil { clip.bounds.origin.y == start }
        _ = window
    }

    @Test("A list that routes only the page keys passes Return up as a key")
    func pageOnlyListKeepsReturnAKey() throws {
        let rows = Rows()
        let outline = CheckboxOutlineView()
        let container = NewlineAnsweringView(frame: NSRect(x: 0, y: 0, width: 200, height: 120))
        let window = mount(outline, in: container, rows: rows)

        try press(.returnKey, in: outline)

        #expect(container.keyDowns == 1)
        #expect(container.newlines == 0)
        _ = window
    }

    @Test("Return on the connections strip reaches its controller")
    func railReturnReachesController() throws {
        let rows = Rows()
        let controller = RailController()
        let table = WorkspaceRailOutlineView(frame: .zero)
        let window = mount(table, in: controller.view, rows: rows)

        try press(.returnKey, in: table)

        #expect(controller.opened == 1)
        _ = window
    }
}
