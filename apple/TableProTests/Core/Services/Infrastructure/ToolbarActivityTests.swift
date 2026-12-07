//
//  ToolbarActivityTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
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
        safeMode: SafeModeStatus? = nil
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
            safeMode: safeMode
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
        let view = ToolbarActivityView(databaseMenu: NSMenu(), schemaMenu: NSMenu(), safeModeMenu: NSMenu())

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
        let view = ToolbarActivityView(databaseMenu: NSMenu(), schemaMenu: NSMenu(), safeModeMenu: NSMenu())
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
                #expect(database.frame.width >= 60, "at \(candidate) pt the database button is \(database.frame.width) pt")
            }
            if schemaShows {
                #expect(schema.frame.width >= 60, "at \(candidate) pt the schema button is \(schema.frame.width) pt")
            }
            #expect(!(schemaShows && !databaseShows), "at \(candidate) pt the schema outlasted the database")
            sawSchemaLeave = sawSchemaLeave || !schemaShows
            sawDatabaseLeave = sawDatabaseLeave || !databaseShows
        }
        #expect(sawSchemaLeave)
        #expect(sawDatabaseLeave)
    }

    @MainActor
    private static func scopeButton(_ entityName: String, in stack: NSStackView) -> NSButton? {
        stack.views
            .compactMap { $0 as? NSButton }
            .first { $0.accessibilityLabel()?.hasPrefix(entityName + " ") == true }
    }
}
