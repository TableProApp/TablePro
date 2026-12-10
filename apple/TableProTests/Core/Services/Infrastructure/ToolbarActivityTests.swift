//
//  ToolbarActivityTests.swift
//  TableProTests
//

import AppKit
import Foundation
@testable import TablePro
import TableProConnectionLibrary
import TableProPluginKit
import TableProTestSupport
import Testing

struct ToolbarActivityTests {
    private static let database = ToolbarActivity.Scope(entityName: "Database", name: "main")
    private static let schema = ToolbarActivity.Scope(entityName: "Schema", name: "public")

    private static func resolve(
        connection: ConnectionDisplayStatus = .connected,
        switchingTo: String? = nil,
        isExecuting: Bool = false,
        startedAt: ContinuousClock.Instant? = nil,
        switchable: [ContainerSwitchTarget] = [.database, .schema],
        isFileBased: Bool = false,
        schema: ToolbarActivity.Scope? = ToolbarActivityTests.schema,
        safeMode: SafeModeStatus? = nil,
        environment: ConnectionEnvironment = .none,
        action: ConnectionStatusAction? = nil,
        runLocked: [ContainerSwitchTarget] = []
    ) -> ToolbarActivity {
        ToolbarActivity.resolve(
            connection: connection,
            switchingTo: switchingTo,
            isExecuting: isExecuting,
            executionStartedAt: startedAt,
            switchable: switchable,
            isFileBased: isFileBased,
            database: Self.database,
            schema: schema,
            safeMode: safeMode,
            environment: environment,
            connectionAction: action,
            runLocked: runLocked
        )
    }

    // MARK: - Status

    @Test("A live session reads Connected, and a run in the selected tab keeps the word")
    func restAndRunReadConnected() {
        let start = ContinuousClock.now
        let rest = Self.resolve()
        #expect(rest.status == .connection(.connected))
        #expect(rest.statusTitle == String(localized: "Connected"))
        #expect(rest.statusHelp == nil)
        #expect(rest.isUp)
        #expect(!rest.showsProgress)

        let running = Self.resolve(isExecuting: true, startedAt: start)
        #expect(running.status == .running(since: start))
        #expect(running.statusTitle == String(localized: "Connected"))
        #expect(running.isUp)
        #expect(!running.showsProgress, "a run's spinner waits for the reveal policy")
    }

    @MainActor
    @Test("Every engine reads Connected at rest, with or without a database or schema part")
    func everyEngineReadsConnectedAtRest() throws {
        let types = DatabaseType.allKnownTypes
        #expect(types.contains(.sqlite))
        #expect(types.contains(.postgresql))
        let view = Self.makeView()
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)

        for type in types {
            let activity = ToolbarActivity.resolve(
                connection: .connected,
                isExecuting: false,
                executionStartedAt: nil,
                switchable: PluginManager.shared.switchableContainers(for: type),
                isFileBased: PluginManager.shared.connectionMode(for: type) == .fileBased,
                database: Self.database,
                schema: Self.schema,
                safeMode: SafeModeStatus(level: .silent, floor: nil)
            )
            view.apply(activity, force: true)
            let shown = Self.drawn(in: stack)
            #expect(activity.statusTitle == String(localized: "Connected"), "\(type.rawValue)")
            #expect(Self.words(shown) == [String(localized: "Connected")], "\(type.rawValue)")
            #expect(!shown.contains { $0 is NSProgressIndicator }, "\(type.rawValue)")
            #expect(Self.statusButton(in: stack)?.isHidden != false, "\(type.rawValue)")
        }
    }

    @Test("Dialing and redialing read the rail's words with progress", arguments: [
        (ConnectionDisplayStatus.connecting, "Connecting"),
        (.reconnecting(attempt: 1, of: 1), "Reconnecting"),
    ])
    func dialingStatus(connection: ConnectionDisplayStatus, key: String) {
        let activity = Self.resolve(connection: connection)
        #expect(activity.statusTitle == String(localized: String.LocalizationValue(key)))
        #expect(activity.showsProgress)
        #expect(!activity.needsConnection)
    }

    @Test("The recovery loop names its attempt")
    func reconnectingNamesTheAttempt() {
        let activity = Self.resolve(connection: .reconnecting(attempt: 2, of: 10))
        #expect(activity.statusTitle == String(format: String(localized: "Reconnecting (%lld of %lld)"), 2, 10))
        #expect(activity.isLive, "the scopes stay usable while the loop redials")
    }

    @Test("A database switch that reconnects names its target, not a reconnect")
    func databaseSwitchNamesItsTarget() {
        let activity = Self.resolve(switchingTo: "analytics")
        #expect(activity.status == .switchingDatabase("analytics"))
        #expect(activity.statusTitle == String(format: String(localized: "Switching to %@…"), "analytics"))
        #expect(activity.showsProgress)
        #expect(Self.resolve(connection: .lost(cause: nil), switchingTo: "analytics").status == .connection(.lost(cause: nil)))
    }

    @Test("Lost, failed and not connected are a button that runs the Database menu's command", arguments: [
        (ConnectionDisplayStatus.lost(cause: "timeout"), "Connection lost", "bolt.slash.fill" as String?, ConnectionStatusAction.reconnect),
        (.failed(cause: "refused"), "Couldn't connect", "exclamationmark.triangle.fill", .connect),
        (.notConnected, "Not Connected", nil, .connect),
    ])
    func unavailableStatesOfferTheMenuCommand(
        connection: ConnectionDisplayStatus,
        key: String,
        symbol: String?,
        action: ConnectionStatusAction
    ) {
        let activity = Self.resolve(connection: connection, action: action)
        #expect(activity.needsConnection)
        #expect(activity.statusTitle == String(localized: String.LocalizationValue(key)))
        #expect(activity.statusSymbol == symbol)
        #expect(activity.statusAction == action)
        #expect(!activity.isLive)
        #expect(Self.resolve(connection: connection, action: nil).statusAction == nil)
        #expect(Self.resolve(connection: connection, action: .cancel).statusAction == nil)
    }

    @Test("The help names the cause; not connected names what the button does")
    func statusHelp() {
        let lost = Self.resolve(connection: .lost(cause: "server closed the connection"), action: .reconnect)
        #expect(lost.statusHelp == ConnectionStatusPresentation(.lost(cause: "server closed the connection")).help)
        #expect(Self.resolve(connection: .notConnected, action: .connect).statusHelp == String(localized: "Connect"))
    }

    @MainActor
    @Test("Only this window's own switch reads as switching; a first connect still dialing does not")
    func switchTargetNeedsTheWindowsOwnSwitch() {
        var session = ConnectionSession(connection: TestFixtures.makeConnection(database: "analytics", type: .postgresql))
        session.status = .connecting

        #expect(MainWindowToolbar.databaseSwitchTarget(status: .connected, session: session, windowIsSwitching: true) == "analytics")
        #expect(MainWindowToolbar.databaseSwitchTarget(status: .connected, session: session, windowIsSwitching: false) == nil)
        #expect(MainWindowToolbar.databaseSwitchTarget(status: .connecting, session: session, windowIsSwitching: true) == nil)

        session.recovery = ConnectionRecoveryProgress(attempt: 1, cause: nil)
        #expect(MainWindowToolbar.databaseSwitchTarget(status: .connected, session: session, windowIsSwitching: true) == nil)

        session.recovery = nil
        session.status = .connected
        #expect(MainWindowToolbar.databaseSwitchTarget(status: .connected, session: session, windowIsSwitching: true) == nil)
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
        #expect(!ToolbarActivity.namesDatabase(switchable: [.database], isFileBased: true))
        #expect(ToolbarActivity.namesDatabase(switchable: [.database], isFileBased: false))
        #expect(!ToolbarActivity.namesDatabase(switchable: [.schema], isFileBased: false))
    }

    @Test("An unnamed schema draws no empty segment")
    func emptySchemaIsHidden() {
        #expect(Self.resolve(schema: ToolbarActivity.Scope(entityName: "Schema", name: "")).schema == nil)
        #expect(Self.resolve(schema: nil).schema == nil)
    }

    // MARK: - Text

    @Test("A run reports its elapsed time to a tenth of a second")
    func runningCarriesElapsedTime() {
        let now = ContinuousClock.now
        let activity = Self.resolve(isExecuting: true, startedAt: now - .milliseconds(1_200))
        let tenths = 1.2.formatted(.number.precision(.fractionLength(1)))
        #expect(activity.runningText(at: now) == String(format: String(localized: "Running, %@ s"), tenths))
        #expect(Self.resolve(isExecuting: true).runningText() == String(localized: "Running"))
    }

    @Test("Elapsed time never runs backwards")
    func elapsedClampsAtZero() {
        let now = ContinuousClock.now
        let zero = 0.0.formatted(.number.precision(.fractionLength(1)))
        #expect(ToolbarActivity.elapsedText(since: now + .seconds(2), now: now) == zero)
    }

    @Test("VoiceOver reads the scopes, connected, then the environment with Safe Mode")
    func accessibilityLabelReadsInOrder() {
        let safeMode = SafeModeStatus(level: .alert, floor: nil)
        let activity = Self.resolve(safeMode: safeMode, environment: .production)
        let pair = String(localized: "%1$@ %2$@", comment: "A container kind and its name, as in Database main")
        let expected = [
            String(format: pair, "Database", "main"),
            String(format: pair, "Schema", "public"),
            String(localized: "connected"),
            String(format: String(localized: "%1$@, Safe Mode: %2$@"), String(localized: "Production environment"), SafeModeLevel.alert.displayName),
        ].joined(separator: ", ")

        #expect(activity.accessibilityLabel() == expected)
    }

    @Test("A status replaces connected in the spoken label")
    func accessibilityLabelSpeaksTheStatus() {
        let lost = Self.resolve(connection: .lost(cause: "timeout"), switchable: [])
        #expect(lost.accessibilityLabel() == ConnectionStatusPresentation(.lost(cause: "timeout")).accessibilityStatus)

        let now = ContinuousClock.now
        let running = Self.resolve(isExecuting: true, startedAt: now - .seconds(2), switchable: [])
        #expect(running.accessibilityLabel(at: now) == running.runningText(at: now))
    }

    @Test("Safe Mode carries the environment word, and only its symbol without one")
    func safeModeTitleIsTheEnvironment() {
        let safeMode = SafeModeStatus(level: .silent, floor: nil)
        #expect(Self.resolve(safeMode: safeMode, environment: .staging).safeModeTitle == String(localized: "Staging"))
        #expect(Self.resolve(safeMode: safeMode).safeModeTitle.isEmpty)
        #expect(
            Self.resolve(safeMode: safeMode).safeModeAccessibilityLabel
                == String(format: String(localized: "Safe Mode: %@"), SafeModeLevel.silent.displayName)
        )
    }

    // MARK: - Run reveal

    @Test("A run that ends inside the grace never shows the spinner")
    func fastRunNeverReveals() {
        var reveal = ToolbarRunReveal()
        let start = ContinuousClock.now
        let wait = reveal.update(isRunning: true, since: start, now: start)
        #expect(wait == LoadingRevealPolicy.grace)
        #expect(!reveal.isRevealed)
        #expect(reveal.update(isRunning: false, since: nil, now: start + .milliseconds(9)) == nil)
        #expect(!reveal.isRevealed)
    }

    @Test("A slow run shows the spinner after the grace and keeps it for the dwell")
    func slowRunRevealsAndDwells() {
        var reveal = ToolbarRunReveal()
        let start = ContinuousClock.now
        _ = reveal.update(isRunning: true, since: start, now: start)
        let revealedAt = start + LoadingRevealPolicy.grace
        #expect(reveal.update(isRunning: true, since: start, now: revealedAt) == nil)
        #expect(reveal.isRevealed)

        let ended = revealedAt + .milliseconds(100)
        #expect(reveal.update(isRunning: false, since: nil, now: ended) == .milliseconds(400))
        #expect(reveal.isRevealed)
        #expect(reveal.update(isRunning: false, since: nil, now: revealedAt + LoadingRevealPolicy.minimumDwell) == nil)
        #expect(!reveal.isRevealed)
    }

    @Test("Switching to another running tab counts that run's grace, not the previous run's")
    func switchedRunCountsItsOwnGrace() {
        var reveal = ToolbarRunReveal()
        let first = ContinuousClock.now
        _ = reveal.update(isRunning: true, since: first, now: first)
        let second = first + .milliseconds(400)

        #expect(reveal.update(isRunning: true, since: second, now: second) == LoadingRevealPolicy.grace)
        #expect(reveal.update(isRunning: true, since: second, now: second + .milliseconds(200)) == .milliseconds(300))
        #expect(!reveal.isRevealed)
    }

    @Test("A run already past the grace when first seen shows at once")
    func lateObservedRunRevealsAtOnce() {
        var reveal = ToolbarRunReveal()
        let now = ContinuousClock.now
        #expect(reveal.update(isRunning: true, since: now - .seconds(3), now: now) == nil)
        #expect(reveal.isRevealed)
    }

    @MainActor
    @Test("The area hugs its content: no resting room around short names")
    func idealWidthHugsTheContent() {
        let view = Self.makeView()
        let safeMode = SafeModeStatus(level: .silent, floor: nil)

        view.apply(Self.resolve(switchable: [.database], isFileBased: true, safeMode: safeMode), force: true)
        let statusAndSafeMode = view.intrinsicContentSize.width
        view.apply(Self.resolve(safeMode: safeMode), force: true)
        let scoped = view.intrinsicContentSize.width
        view.apply(Self.resolve(safeMode: safeMode, environment: .production), force: true)
        let withEnvironment = view.intrinsicContentSize.width

        #expect(statusAndSafeMode > 0)
        #expect(statusAndSafeMode < 140, "Connected and the Safe Mode symbol take \(statusAndSafeMode) pt")
        #expect(scoped > statusAndSafeMode)
        #expect(scoped < 380, "short names once sat in a 380 pt area")
        #expect(withEnvironment > scoped)
    }

    // A scope squeezed past its floor once showed its symbol with no name.
    @MainActor
    @Test("Narrowing, a scope keeps a readable name or leaves, and the schema leaves before the database")
    func scopesLeaveRatherThanShrinkToTheirSymbol() throws {
        let view = Self.makeView()
        let activity = ToolbarActivity.resolve(
            connection: .lost(cause: nil),
            isExecuting: false,
            executionStartedAt: nil,
            switchable: [.database, .schema],
            isFileBased: false,
            database: ToolbarActivity.Scope(entityName: "Database", name: "analytics_warehouse"),
            schema: ToolbarActivity.Scope(entityName: "Schema", name: "reporting_snapshots"),
            safeMode: SafeModeStatus(level: .silent, floor: nil),
            environment: .production,
            connectionAction: .reconnect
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
        let status = try #require(Self.statusButton(in: stack))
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
            #expect(!status.isHidden, "at \(candidate) pt the status left")
            sawSchemaLeave = sawSchemaLeave || !schemaShows
            sawDatabaseLeave = sawDatabaseLeave || !databaseShows
        }
        #expect(sawSchemaLeave)
        #expect(sawDatabaseLeave)
    }

    @MainActor
    @Test("A lost connection's button runs the handler; with the command off it is dimmed and does nothing")
    func statusButtonRunsTheMenuCommand() throws {
        let view = Self.makeView()
        var runs = 0
        view.onStatusAction = { runs += 1 }
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)

        view.apply(Self.resolve(connection: .lost(cause: "timeout"), action: .reconnect), force: true)
        let button = try #require(Self.statusButton(in: stack))
        #expect(!button.isHidden)
        #expect(button.title == String(localized: "Connection lost"))
        #expect(button.image?.accessibilityDescription == button.title, "VoiceOver hears the status, not the symbol's name")
        #expect(button.contentTintColor == nil, "the symbol takes the title's color")
        #expect(button.toolTip == ConnectionStatusPresentation(.lost(cause: "timeout")).help)
        button.performClick(nil)
        #expect(runs == 1)

        view.apply(Self.resolve(connection: .lost(cause: "timeout"), action: nil), force: true)
        #expect(!button.isEnabled)

        view.apply(Self.resolve(), force: true)
        #expect(button.isHidden)
    }

    @MainActor
    @Test("At rest the status reads Connected with no spinner")
    func restDrawsConnected() throws {
        let view = Self.makeView()
        view.apply(Self.resolve(safeMode: SafeModeStatus(level: .silent, floor: nil)), force: true)
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)
        let shown = Self.drawn(in: stack)
        #expect(Self.words(shown) == [String(localized: "Connected")])
        #expect(!shown.contains { $0 is NSProgressIndicator })
        #expect(Self.statusButton(in: stack)?.isHidden != false)

        view.apply(Self.resolve(connection: .connecting), force: true)
        let dialing = Self.drawn(in: stack)
        #expect(dialing.contains { $0 is NSProgressIndicator })
        #expect(dialing.compactMap { $0 as? NSTextField }.first?.stringValue == String(localized: "Connecting"))
    }

    // A spinner beside "Connected" reads as a dial, and a run that resized the area made a scope blink as it ended.
    @MainActor
    @Test("A run keeps Connected through the grace, then its spinner takes the word's place at the same width")
    func runSpinnerTakesTheWordsPlace() throws {
        let rest = Self.makeView()
        rest.apply(Self.resolve(), force: true)
        let fast = Self.makeView()
        fast.apply(Self.resolve(isExecuting: true, startedAt: .now), force: true)
        let fastStack = try #require(fast.subviews.compactMap { $0 as? NSStackView }.first)
        let early = Self.drawn(in: fastStack)
        #expect(Self.words(early) == [String(localized: "Connected")])
        #expect(!early.contains { $0 is NSProgressIndicator })

        let slow = Self.makeView()
        slow.apply(Self.resolve(isExecuting: true, startedAt: .now - .seconds(3)), force: true)
        let slowStack = try #require(slow.subviews.compactMap { $0 as? NSStackView }.first)
        let revealed = Self.drawn(in: slowStack)
        #expect(revealed.contains { $0 is NSProgressIndicator })
        #expect(!revealed.contains { $0 is NSTextField })
        #expect(slow.intrinsicContentSize.width == rest.intrinsicContentSize.width)
        #expect(fast.intrinsicContentSize.width == rest.intrinsicContentSize.width)

        slow.apply(Self.resolve(connection: .reconnecting(attempt: 1, of: 10)), force: true)
        let redialing = Self.drawn(in: slowStack)
        #expect(redialing.filter { $0 is NSProgressIndicator }.count == 1)
        #expect(
            redialing.compactMap { $0 as? NSTextField }.map(\.stringValue)
                == [ConnectionStatusPresentation(.reconnecting(attempt: 1, of: 10)).label],
            "a dial names itself while a run's spinner still dwells"
        )
    }

    // The connected word is a borderless button now, since a click opens the connection's details.
    @MainActor
    private static func words(_ views: [NSView]) -> [String] {
        views.compactMap { view in
            if let field = view as? NSTextField { return field.stringValue }
            guard let button = view as? NSButton, !(button is NSPopUpButton), !button.isBordered, !button.title.isEmpty
            else { return nil }
            return button.title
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
        // The scopes show once the area has a width to fit them in.
        view.frame = NSRect(x: 0, y: 0, width: 520, height: 28)
        view.layoutSubtreeIfNeeded()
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
            #expect(drawn?.accessibilityDescription == "Safe Mode: \(level.displayName)")
        }
    }

    @MainActor
    @Test("VoiceOver names each scope pull-down by what it switches, not by its symbol")
    func scopePullDownsNameTheirKind() throws {
        let view = Self.makeView()
        view.apply(Self.resolve(), force: true)
        let stack = try #require(view.subviews.compactMap { $0 as? NSStackView }.first)

        for entityName in ["Database", "Schema"] {
            let button = try #require(Self.scopeButton(entityName, in: stack) as? NSPopUpButton)
            #expect((button.cell as? NSPopUpButtonCell)?.menuItem?.image?.accessibilityDescription == entityName)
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
    @Test("In a real toolbar the area takes its ideal width and shows Safe Mode", arguments: [false, true])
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
            let safeMode = try #require(stack.arrangedSubviews.last as? NSPopUpButton)
            let tolerance = 1 / window.backingScaleFactor
            #expect(abs(view.frame.width - view.intrinsicContentSize.width) <= tolerance, "the area is \(view.frame)")
            #expect(safeMode.frame.width > 0 && safeMode.frame.height > 0, "Safe Mode is \(safeMode.frame)")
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

    // The views the area draws, with the status slot's word or run spinner in place of the slot.
    @MainActor
    private static func drawn(in stack: NSStackView) -> [NSView] {
        stack.arrangedSubviews.filter { !$0.isHidden }.flatMap { view in
            type(of: view) == NSView.self ? view.subviews.filter { !$0.isHidden } : [view]
        }
    }

    @MainActor
    private static func statusButton(in stack: NSStackView) -> NSButton? {
        stack.arrangedSubviews.first { $0 is NSButton && !($0 is NSPopUpButton) } as? NSButton
    }

    @MainActor
    private static func scopeButton(_ entityName: String, in stack: NSStackView) -> NSButton? {
        stack.views
            .compactMap { $0 as? NSButton }
            .first { $0.accessibilityLabel()?.hasPrefix(entityName + " ") == true }
    }
}
