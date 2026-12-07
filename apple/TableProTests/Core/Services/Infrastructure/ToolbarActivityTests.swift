//
//  ToolbarActivityTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProTestSupport
import Testing

struct ToolbarActivityTests {
    private static let database = ToolbarActivity.Scope(entityName: "Database", name: "main")
    private static let schema = ToolbarActivity.Scope(entityName: "Schema", name: "public")

    private static func resolve(
        phase: ConnectionWindowPhase? = .connected,
        state: ToolbarConnectionState? = .connected,
        isExecuting: Bool = false,
        startedAt: ContinuousClock.Instant? = nil,
        switchable: [ContainerSwitchTarget] = [.database, .schema],
        isFileBased: Bool = false,
        schema: ToolbarActivity.Scope? = ToolbarActivityTests.schema,
        safeMode: SafeModeStatus? = nil,
        runLocked: [ContainerSwitchTarget] = []
    ) -> ToolbarActivity {
        ToolbarActivity.resolve(
            phase: phase,
            connectionState: state,
            isExecuting: isExecuting,
            executionStartedAt: startedAt,
            switchable: switchable,
            isFileBased: isFileBased,
            database: Self.database,
            schema: schema,
            safeMode: safeMode,
            runLocked: runLocked
        )
    }

    // MARK: - Status

    @Test("A live session reads Connected, and Running while the selected tab runs")
    func liveStatus() {
        let start = ContinuousClock.now
        #expect(Self.resolve().status == .connected)
        #expect(Self.resolve(isExecuting: true, startedAt: start).status == .running(since: start))
        #expect(Self.resolve(isExecuting: true).status == .running(since: nil))
    }

    // The health monitor redials under a connected window, so the session's own connecting state is a reconnect.
    @Test("A first dial is Connecting; a redial under a connected window is Reconnecting")
    func dialingStatus() {
        #expect(Self.resolve(phase: .connecting, state: .connecting).status == .connecting)
        #expect(Self.resolve(phase: .connecting, state: nil).status == .connecting)
        #expect(Self.resolve(phase: .connected, state: .connecting).status == .reconnecting)
    }

    @Test("A failure reads Disconnected and keeps its message for the tooltip")
    func failureStatus() {
        let failed = Self.resolve(state: .error("Connection refused"))
        #expect(failed.status == .disconnected)
        #expect(failed.failureMessage == "Connection refused")
        #expect(Self.resolve(state: .error("")).failureMessage == nil)
        #expect(Self.resolve(state: .disconnected).status == .disconnected)
        #expect(Self.resolve(phase: nil, state: nil).status == .disconnected)
    }

    @Test("Only a run or a dial shows the spinner")
    func busyStates() {
        #expect(ToolbarActivity(database: nil, schema: nil, status: .running(since: nil), safeMode: nil, failureMessage: nil).isBusy)
        #expect(ToolbarActivity(database: nil, schema: nil, status: .connecting, safeMode: nil, failureMessage: nil).isBusy)
        #expect(ToolbarActivity(database: nil, schema: nil, status: .reconnecting, safeMode: nil, failureMessage: nil).isBusy)
        #expect(!ToolbarActivity(database: nil, schema: nil, status: .connected, safeMode: nil, failureMessage: nil).isBusy)
        #expect(!ToolbarActivity.empty.isBusy)
    }

    // MARK: - Scopes

    @Test("Each scope shows only where the engine switches it")
    func scopesFollowTheEngine() {
        let both = Self.resolve()
        #expect(both.database == Self.database)
        #expect(both.schema == Self.schema)

        let databaseOnly = Self.resolve(switchable: [.database])
        #expect(databaseOnly.database == Self.database)
        #expect(databaseOnly.schema == nil)

        let neither = Self.resolve(switchable: [])
        #expect(neither.database == nil)
        #expect(neither.schema == nil)
    }

    @Test("A file-based engine has no database to switch")
    func fileBasedHidesTheDatabase() {
        #expect(Self.resolve(isFileBased: true).database == nil)
    }

    @Test("An unnamed schema draws no empty segment")
    func emptySchemaIsHidden() {
        #expect(Self.resolve(schema: ToolbarActivity.Scope(entityName: "Schema", name: "")).schema == nil)
        #expect(Self.resolve(schema: nil).schema == nil)
    }

    // MARK: - Text

    @Test("The status text names each state", arguments: [
        (ToolbarActivity.Status.connected, "Connected"),
        (.running(since: nil), "Running"),
        (.connecting, "Connecting"),
        (.reconnecting, "Reconnecting"),
        (.disconnected, "Disconnected"),
    ])
    func statusText(status: ToolbarActivity.Status, key: String) {
        let activity = ToolbarActivity(database: nil, schema: nil, status: status, safeMode: nil, failureMessage: nil)
        #expect(activity.statusText() == String(localized: String.LocalizationValue(key)))
    }

    @Test("A run reports its elapsed time to a tenth of a second")
    func runningCarriesElapsedTime() {
        let now = ContinuousClock.now
        let activity = ToolbarActivity(
            database: nil,
            schema: nil,
            status: .running(since: now - .milliseconds(1_200)),
            safeMode: nil,
            failureMessage: nil
        )
        let tenths = 1.2.formatted(.number.precision(.fractionLength(1)))
        #expect(activity.statusText(at: now) == String(format: String(localized: "Running, %@ s"), tenths))
    }

    @Test("Elapsed time never runs backwards")
    func elapsedClampsAtZero() {
        let now = ContinuousClock.now
        let zero = 0.0.formatted(.number.precision(.fractionLength(1)))
        #expect(ToolbarActivity.elapsedText(since: now + .seconds(2), now: now) == zero)
    }

    @Test("VoiceOver reads the whole area as one label, in drawing order")
    func accessibilityLabelReadsInOrder() {
        let safeMode = SafeModeStatus(level: .alert, floor: nil)
        let activity = Self.resolve(safeMode: safeMode)
        let pair = String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main")
        let expected = [
            String(format: pair, "Database", "main"),
            String(format: pair, "Schema", "public"),
            String(localized: "Connected"),
            String(format: String(localized: "Safe Mode: %@"), SafeModeLevel.alert.displayName),
        ].joined(separator: ", ")

        #expect(activity.accessibilityLabel() == expected)
    }

    @Test("Without scopes or Safe Mode the label is the status alone")
    func accessibilityLabelWithoutScopes() {
        let activity = Self.resolve(switchable: [])
        #expect(activity.accessibilityLabel() == String(localized: "Connected"))
    }

    @MainActor
    @Test("With no database or schema the area hugs its status; with both it keeps its resting room")
    func idealWidthFollowsTheScopes() {
        let view = Self.makeView()

        view.apply(Self.resolve(switchable: [.database], isFileBased: true), force: true)
        let statusOnly = view.intrinsicContentSize.width
        view.apply(Self.resolve(), force: true)
        let scoped = view.intrinsicContentSize.width

        #expect(statusOnly < 200)
        #expect(statusOnly > 0)
        #expect(scoped >= 380)
    }

    // A scope squeezed past its floor once showed its symbol with no name.
    @MainActor
    @Test("Narrowing, a scope keeps a readable name or leaves, and the schema leaves before the database")
    func scopesLeaveRatherThanShrinkToTheirSymbol() throws {
        let view = Self.makeView()
        let activity = ToolbarActivity.resolve(
            phase: .connected,
            connectionState: .connected,
            isExecuting: false,
            executionStartedAt: nil,
            switchable: [.database, .schema],
            isFileBased: false,
            database: ToolbarActivity.Scope(entityName: "Database", name: "analytics_warehouse"),
            schema: ToolbarActivity.Scope(entityName: "Schema", name: "reporting_snapshots"),
            safeMode: SafeModeStatus(level: .silent, floor: nil)
        )
        view.apply(activity, force: true)

        let root = NSView(frame: NSRect(x: 0, y: 0, width: 800, height: 52))
        view.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(view)
        let width = view.widthAnchor.constraint(equalToConstant: 520)
        // NSToolbar sizes a view item at about this priority.
        width.priority = NSLayoutConstraint.Priority(200)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            view.centerYAnchor.constraint(equalTo: root.centerYAnchor),
            width,
        ])

        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        let database = try #require(Self.scopeButton("Database", in: stack))
        let schema = try #require(Self.scopeButton("Schema", in: stack))
        var sawSchemaLeave = false
        var sawDatabaseLeave = false

        for candidate in stride(from: 520, through: 110, by: -10) {
            width.constant = CGFloat(candidate)
            root.layoutSubtreeIfNeeded()
            let databaseShows = database.superview != nil && !database.isHidden
            let schemaShows = schema.superview != nil && !schema.isHidden
            if databaseShows {
                Self.expectAtFloor(database, at: candidate)
            }
            if schemaShows {
                Self.expectAtFloor(schema, at: candidate)
            }
            #expect(!(schemaShows && !databaseShows), "at \(candidate) pt the schema outlasted the database")
            sawSchemaLeave = sawSchemaLeave || !schemaShows
            sawDatabaseLeave = sawDatabaseLeave || !databaseShows
        }
        #expect(sawSchemaLeave)
        #expect(sawDatabaseLeave)
    }

    // The elapsed time widened the status without new thresholds, so a scope squeezed under its floor while a query ran.
    @MainActor
    @Test("While a query runs, a scope leaves rather than shrink as the elapsed time grows")
    func elapsedTimeKeepsScopesAboveTheirFloor() async throws {
        let view = Self.makeView()
        view.apply(ToolbarActivity.resolve(
            phase: .connected,
            connectionState: .connected,
            isExecuting: true,
            executionStartedAt: .now - .milliseconds(999_850),
            switchable: [.database, .schema],
            isFileBased: false,
            database: ToolbarActivity.Scope(entityName: "Database", name: "analytics_warehouse"),
            schema: ToolbarActivity.Scope(entityName: "Schema", name: "reporting_snapshots"),
            safeMode: nil
        ), force: true)
        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 800, height: 52),
            styleMask: [.borderless],
            backing: .buffered,
            defer: true
        )
        window.isReleasedWhenClosed = false
        let root = try #require(window.contentView)
        view.translatesAutoresizingMaskIntoConstraints = false
        root.addSubview(view)
        let width = view.widthAnchor.constraint(equalToConstant: 520)
        width.priority = NSLayoutConstraint.Priority(200)
        NSLayoutConstraint.activate([
            view.leadingAnchor.constraint(equalTo: root.leadingAnchor),
            view.centerYAnchor.constraint(equalTo: root.centerYAnchor),
            width,
        ])
        root.layoutSubtreeIfNeeded()

        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        let status = try #require(stack.views.compactMap { $0 as? NSTextField }.first)
        let before = status.stringValue.count
        // The ticker crosses 1,000 s, which adds a digit and a separator.
        try await waitUntil { status.stringValue.count > before }

        let database = try #require(Self.scopeButton("Database", in: stack))
        let schema = try #require(Self.scopeButton("Schema", in: stack))
        for candidate in stride(from: 520, through: 110, by: -2) {
            width.constant = CGFloat(candidate)
            root.layoutSubtreeIfNeeded()
            for button in [database, schema] where button.superview != nil && !button.isHidden {
                Self.expectAtFloor(button, at: candidate)
            }
        }
    }

    @MainActor
    private final class StubMenu: NSObject, NSMenuDelegate {
        private let titles: [String]

        init(_ titles: [String] = []) {
            self.titles = titles
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            for title in titles {
                menu.addItem(withTitle: title, action: nil, keyEquivalent: "")
            }
        }
    }

    @MainActor
    private static func makeView(databases: [String] = []) -> ToolbarActivityView {
        ToolbarActivityView(
            databaseMenuDelegate: StubMenu(databases),
            schemaMenuDelegate: StubMenu(),
            safeModeMenuDelegate: StubMenu()
        )
    }

    // A pull-down shows its menu from the second item, so a delegate's fill alone lost its first entry.
    @MainActor
    @Test("A scope's pull-down keeps a title item above every entry its delegate fills, on each open")
    func pullDownKeepsItsTitleItem() throws {
        let view = Self.makeView(databases: ["main", "analytics"])
        view.apply(Self.resolve(), force: true)
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        let database = try #require(Self.scopeButton("Database", in: stack) as? NSPopUpButton)
        let menu = try #require(database.menu)

        menu.delegate?.menuNeedsUpdate?(menu)
        menu.delegate?.menuNeedsUpdate?(menu)

        #expect(database.pullsDown)
        #expect(database.title == "main")
        #expect(menu.items.map { $0.title } == ["", "main", "analytics"])
    }

    @Test("A running query tab locks the dimensions it holds, each saying why")
    func runLockNamesEachDimension() {
        let open = Self.resolve()
        #expect(open.database?.lockReason == nil)
        #expect(open.schema?.lockReason == nil)

        let both = Self.resolve(isExecuting: true, runLocked: [.database, .schema])
        #expect(both.database?.lockReason?.contains("Database") == true)
        #expect(both.schema?.lockReason?.contains("Schema") == true)

        let database = Self.resolve(isExecuting: true, runLocked: [.database])
        #expect(database.database?.lockReason != nil)
        #expect(database.schema?.lockReason == nil)
    }

    @MainActor
    @Test("A locked scope's button is dimmed and its tooltip gives the reason")
    func lockedScopeButtonIsDimmed() throws {
        let view = Self.makeView()
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)

        view.apply(Self.resolve(isExecuting: true, runLocked: [.database]), force: true)
        let database = try #require(Self.scopeButton("Database", in: stack) as? NSPopUpButton)
        let schema = try #require(Self.scopeButton("Schema", in: stack) as? NSPopUpButton)
        #expect(!database.isEnabled)
        #expect(database.toolTip == Self.resolve(runLocked: [.database]).database?.lockReason)
        #expect(schema.isEnabled)

        view.apply(Self.resolve(), force: true)
        #expect(database.isEnabled)
        #expect(database.toolTip == "Switch Database")
    }

    @MainActor
    @Test("The chevron between the scopes is decoration VoiceOver skips")
    func chevronIsHiddenFromAccessibility() throws {
        let view = Self.makeView()
        view.apply(Self.resolve(), force: true)
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        let roles = (stack.accessibilityChildren() ?? []).compactMap { ($0 as? NSAccessibilityProtocol)?.accessibilityRole() }

        #expect(!roles.isEmpty)
        #expect(!roles.contains(.image))
    }

    // A pull-down that keeps its own title draws its cell's item, so setting the button's image left the old symbol.
    @MainActor
    @Test("Safe Mode shows the symbol of the level in force")
    func safeModeSymbolFollowsTheLevel() throws {
        let view = Self.makeView()
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        for level in [SafeModeLevel.allCases.first, SafeModeLevel.allCases.last].compactMap({ $0 }) {
            view.apply(Self.resolve(safeMode: SafeModeStatus(level: level, floor: nil)), force: true)
            let button = try #require(stack.views.compactMap { $0 as? NSPopUpButton }.first { $0.accessibilityLabel()?.hasPrefix("Safe Mode") == true })
            let drawn = (button.cell as? NSPopUpButtonCell)?.menuItem?.image
            #expect(drawn?.accessibilityDescription == level.displayName)
        }
    }

    @MainActor
    private final class ToolbarHost: NSObject, NSToolbarDelegate, NSMenuDelegate {
        static let identifier = NSToolbarItem.Identifier("com.TablePro.tests.activity")
        var item: ToolbarActivityItem?

        func toolbar(
            _ toolbar: NSToolbar,
            itemForItemIdentifier itemIdentifier: NSToolbarItem.Identifier,
            willBeInsertedIntoToolbar flag: Bool
        ) -> NSToolbarItem? {
            item
        }

        func toolbarDefaultItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
            [.flexibleSpace, Self.identifier, .flexibleSpace]
        }

        func toolbarAllowedItemIdentifiers(_ toolbar: NSToolbar) -> [NSToolbarItem.Identifier] {
            [.flexibleSpace, Self.identifier]
        }
    }

    // NSToolbar validates only visible items, so an overflowed area kept the scopes of the workspace it last saw.
    @MainActor
    @Test("Opening the overflow menu shows the scopes of the workspace the window shows now")
    func overflowMenuReadsTheWorkspace() throws {
        let stub = StubMenu()
        let item = ToolbarActivityItem(
            itemIdentifier: NSToolbarItem.Identifier("com.TablePro.tests.activity.overflow"),
            databaseMenuDelegate: stub,
            schemaMenuDelegate: stub,
            safeModeMenuDelegate: stub
        )
        var activity = Self.resolve(switchable: [.database], isFileBased: true, schema: nil)
        item.activityProvider = { activity }
        item.validate()
        let menu = try #require(item.menuFormRepresentation?.submenu)
        #expect(menu.items.map { $0.isHidden } == [true, true, false])

        activity = Self.resolve()
        menu.delegate?.menuNeedsUpdate?(menu)

        #expect(menu.items.map { $0.isHidden } == [false, false, false])
    }

    // A stack allowed to clip its views made NSToolbar measure the whole area as empty and draw only the lock.
    @MainActor
    @Test("In a real toolbar the area takes its ideal width and shows its status", arguments: [false, true])
    func toolbarGivesTheAreaItsWidth(scoped: Bool) throws {
        let host = ToolbarHost()
        let item = ToolbarActivityItem(
            itemIdentifier: ToolbarHost.identifier,
            databaseMenuDelegate: host,
            schemaMenuDelegate: host,
            safeModeMenuDelegate: host
        )
        let safeMode = SafeModeStatus(level: .silent, floor: nil)
        let activity = scoped
            ? Self.resolve(safeMode: safeMode)
            : Self.resolve(switchable: [.database], isFileBased: true, schema: nil, safeMode: safeMode)
        item.activityProvider = { activity }
        host.item = item

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1_200, height: 400),
            styleMask: [.titled, .fullSizeContentView],
            backing: .buffered,
            defer: true
        )
        window.isReleasedWhenClosed = false
        let toolbar = NSToolbar(identifier: "com.TablePro.tests.activity.\(scoped)")
        toolbar.delegate = host
        window.toolbarStyle = .unified
        window.toolbar = toolbar
        toolbar.isVisible = true
        // What AppKit's validation pass calls; a window never ordered front gets no pass of its own.
        item.validate()
        window.layoutIfNeeded()

        try withExtendedLifetime(host) {
            let view = try #require(item.view)
            let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
            let status = try #require(stack.views.compactMap { $0 as? NSTextField }.first)
            let tolerance = 1 / window.backingScaleFactor
            #expect(abs(view.frame.width - view.intrinsicContentSize.width) <= tolerance, "the area is \(view.frame)")
            #expect(status.frame.width > 0 && status.frame.height > 0, "the status is \(status.frame)")
            #expect((Self.scopeButton("Database", in: stack)?.isHidden == false) == scoped)
            #expect((Self.scopeButton("Schema", in: stack)?.isHidden == false) == scoped)
        }
        window.orderOut(nil)
    }

    // Measured as the stack lays it out; a frame lands on whole points on a 1x screen.
    @MainActor
    private static func expectAtFloor(_ button: NSButton, at candidate: Int, sourceLocation: SourceLocation = #_sourceLocation) {
        let width = button.alignmentRect(forFrame: button.frame).width
        #expect(
            width >= ToolbarActivityView.scopeFloor - 1,
            "at \(candidate) pt the \(button.accessibilityLabel() ?? "scope") button is \(width) pt",
            sourceLocation: sourceLocation
        )
    }

    @MainActor
    private static func scopeButton(_ entityName: String, in stack: NSStackView) -> NSButton? {
        stack.views
            .compactMap { $0 as? NSButton }
            .first { $0.accessibilityLabel()?.hasPrefix(entityName + " ") == true }
    }
}
