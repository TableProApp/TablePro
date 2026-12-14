//
//  MainWindowToolbarNativeContractTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProUIModels
import Testing

// Each rule is pinned because breaking it produced the toolbar this one replaced.
@MainActor
struct MainWindowToolbarNativeContractTests {
    private func vendedItems() -> [NSToolbarItem] {
        let owner = MainWindowToolbar()
        return MainWindowToolbar.allowedItemIdentifiers
            .compactMap {
                owner.toolbar(owner.managedToolbar, itemForItemIdentifier: $0, willBeInsertedIntoToolbar: true)
            }
            .flatMap { item -> [NSToolbarItem] in
                guard let group = item as? NSToolbarItemGroup else { return [item] }
                return [item] + group.subitems
            }
    }

    // AppKit can only drop a view-backed item whole. The activity area and the view switcher are views on purpose, each
    // with its own `validate()` and overflow entry; a command is never one.
    @Test("No command is backed by a view; only the activity area and the view switcher are")
    func noCommandIsViewBacked() {
        let views: Set<NSToolbarItem.Identifier> = [MainWindowToolbar.activity, MainWindowToolbar.viewSwitcher]
        for item in vendedItems() {
            #expect((item.view != nil) == views.contains(item.itemIdentifier), "\(item.itemIdentifier.rawValue)")
            if views.contains(item.itemIdentifier) {
                #expect(item.menuFormRepresentation?.submenu != nil, "\(item.itemIdentifier.rawValue) overflows inert")
            }
        }
    }

    // Xcode, Finder and System Settings keep the Back/Forward capsule and dim the direction with nowhere to go. Asserted
    // on the vended item: four pure-predicate cases stayed green through the commit that hid the pair.
    @Test("Back and forward are present and dimmed, never absent")
    func navigationIsPresentAndDimmed() throws {
        let owner = MainWindowToolbar()
        let group = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.backForwardGroup,
                willBeInsertedIntoToolbar: true
            ) as? NSToolbarItemGroup
        )

        #expect(group.subitems.count == 2, "The pair is installed unconditionally")
        #expect(group.subitems.map(\.itemIdentifier) == [MainWindowToolbar.navigateBack, MainWindowToolbar.navigateForward])
        #expect(group.isNavigational)

        for subitem in group.subitems {
            #expect(!owner.validateToolbarItem(subitem), "With no connection each direction dims")
        }
    }

    // Measured: titled subitems draw two platters; untitled ones share the one capsule Finder and Xcode draw.
    @Test("Neither navigation arrow carries a title")
    func navigationArrowsShareOneCapsule() throws {
        let owner = MainWindowToolbar()
        let group = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.backForwardGroup,
                willBeInsertedIntoToolbar: true
            ) as? NSToolbarItemGroup
        )

        for subitem in group.subitems {
            #expect(subitem.title.isEmpty, "\(subitem.itemIdentifier.rawValue) must not set a title")
        }
    }

    // Counts what a pointer can hit, groups expanded: counting identifiers once let a two-segment control into a full
    // titlebar. Counted per tab, since Filter and Add Row stand only on a table tab and Run and Stop only on a query tab.
    // Ten is the query tab (sidebar, Back, Forward, activity, New Tab, views, Save, Stop, Run, inspector) and the table
    // tab (New Tab, Filter and Add Row for Stop and Run); Finder ships 8 and Xcode 13. Support TablePro, shown only to
    // someone who has not paid, is counted apart: it is the first to overflow.
    @available(macOS 14.0, *)
    @Test("No tab shows more than ten things to click", arguments: [TabType.query, .table])
    func defaultSetIsNotCrowded(tabKind: TabType) {
        let owner = MainWindowToolbar()
        let spaces: Set<NSToolbarItem.Identifier> = [
            .flexibleSpace, .space, .sidebarTrackingSeparator, .inspectorTrackingSeparator,
        ]
        // With a change staged, the most this tab ever shows.
        let hidden = ToolbarContextResolver.visibility(
            for: ToolbarContext(tabKind: tabKind, resultsMode: .data, pendingChange: .data, acceptsNewRows: true)
                .visibilityKey
        ).hidden
        let targets = MainWindowToolbar.defaultItemIdentifiers
            .filter { !spaces.contains($0) && !hidden.contains($0) && $0 != MainWindowToolbar.supportTablePro }
            .map { identifier -> Int in
                let item = owner.toolbar(
                    owner.managedToolbar,
                    itemForItemIdentifier: identifier,
                    willBeInsertedIntoToolbar: true
                )
                return (item as? NSToolbarItemGroup).map { max($0.subitems.count, 1) } ?? 1
            }
            .reduce(0, +)
        #expect(targets <= 10, "a \(tabKind) tab shows \(targets) hit targets")
    }

    // Xcode's shape: the activity area is the one principal item, a top-level item so a popover can anchor on it.
    @Test("The activity area is the one centred item, and not a group")
    func activityIsTheCentredItem() {
        let owner = MainWindowToolbar()
        #expect(owner.managedToolbar.centeredItemIdentifiers == [MainWindowToolbar.activity])
        let item = owner.toolbar(
            owner.managedToolbar,
            itemForItemIdentifier: MainWindowToolbar.activity,
            willBeInsertedIntoToolbar: true
        )
        #expect(item is ToolbarActivityItem)
    }

    // The HIG: trailing items "remain visible at all window sizes", centre items "collapse into the overflow menu". The
    // prominent action outranks the rest, so it goes last; before any validation it ranks with them. Support TablePro is
    // no command of the window, so it goes first.
    // An icon-only toolbar still draws a title, so the heart carries none; its name is the label VoiceOver reads.
    @Test("Support TablePro is the pink heart alone, named for VoiceOver and the overflow menu")
    func supportItemIsTheSponsorHeart() throws {
        let owner = MainWindowToolbar()
        let item = try #require(owner.toolbar(
            owner.managedToolbar,
            itemForItemIdentifier: MainWindowToolbar.supportTablePro,
            willBeInsertedIntoToolbar: true
        ))
        let image = try #require(item.image)

        #expect(item.title.isEmpty)
        #expect(!image.isTemplate, "a template image draws in the toolbar's gray, not pink")
        #expect(item.label == "Support TablePro")
        #expect(item.toolTip?.isEmpty == false)
        #expect(item.menuFormRepresentation?.title == "Support TablePro")
        #expect(item.menuFormRepresentation?.image != nil)
    }

    @available(macOS 15.0, *)
    @Test("The heart leads the trailing commands in a glass circle of its own")
    func supportItemLeadsTheTrailingCommands() throws {
        let items = MainWindowToolbar.defaultItemIdentifiers
        let index = try #require(items.firstIndex(of: MainWindowToolbar.supportTablePro))

        #expect(items[index - 1] == .flexibleSpace)
        #expect(Array(items[(index + 1)...(index + 2)]) == [.space, MainWindowToolbar.newTab])
    }

    @Test("Commands outrank the centred item when space runs out")
    func commandsOutrankTheCentre() {
        let owner = MainWindowToolbar()
        for identifier in MainWindowToolbar.allowedItemIdentifiers {
            guard let item = owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: identifier,
                willBeInsertedIntoToolbar: true
            ) else { continue }
            let expected: NSToolbarItem.VisibilityPriority = switch identifier {
            case MainWindowToolbar.activity: .standard
            case MainWindowToolbar.supportTablePro: .low
            default: .high
            }
            #expect(item.visibilityPriority == expected, "\(identifier.rawValue)")
        }
    }

    @Test("A prominent item outranks every other command, and drops back when it stops being prominent")
    func prominentItemOverflowsLast() {
        let item = StatefulToolbarItem(itemIdentifier: MainWindowToolbar.run)
        item.label = "Run"
        var isProminent = true
        item.prominenceProvider = { isProminent }
        item.validate()
        #expect(item.visibilityPriority == .prominent)
        #expect(item.title.isEmpty == false)

        isProminent = false
        item.validate()
        #expect(item.visibilityPriority == .high)
        #expect(item.title.isEmpty)
    }

    // The bare check is the HIG's glyph for Save; in a menu row a check marks an item that is on, so the entry has none.
    @Test("The commit control draws the bare check, and its overflow entry draws no image")
    func commitGlyphStaysOutOfTheOverflowEntry() throws {
        let owner = MainWindowToolbar()
        let item = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.saveChanges,
                willBeInsertedIntoToolbar: true
            ) as? StatefulToolbarItem
        )
        let provider = try #require(item.symbolProvider)

        #expect(provider() == ToolbarSymbols.commit)
        #expect(item.image != nil)
        let overflow = try #require(item.menuFormRepresentation)
        #expect(overflow.image == nil)
        #expect(overflow.title == item.label)
        #expect(overflow.action == item.action)
    }

    // Vended with nothing staged: the label is the tab's, so an edit cannot relabel the control and reflow the titlebar.
    @Test("The commit control is labelled with the verb its tab commits with")
    func commitControlNamesItsVerb() throws {
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "db_a"),
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        let owner = MainWindowToolbar()
        coordinator.tabManager.addCreateTableTab()
        #expect(coordinator.toolbarState.pendingChange == nil)
        owner.repoint(to: coordinator)

        let item = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.saveChanges,
                willBeInsertedIntoToolbar: true
            )
        )
        #expect(item.label == String(localized: "Create Table"))
        #expect(item.menuFormRepresentation?.title == String(localized: "Create Table"))

        coordinator.tabManager.addTab()
        coordinator.toolbarState.pendingChange = .createTable
        let query = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.saveChanges,
                willBeInsertedIntoToolbar: true
            )
        )
        #expect(query.label == String(localized: "Save Changes"), "A query tab saves, whatever is staged")
    }

    // The count lives in the prominent title only, so the palette and overflow keep the verb.
    @Test("Save's title counts what it writes, and its label keeps the verb")
    func saveTitleCountsWhatItWrites() throws {
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "db_a"),
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        let owner = MainWindowToolbar()
        coordinator.tabManager.addTab()
        owner.repoint(to: coordinator)
        let item = try #require(
            owner.toolbar(
                owner.managedToolbar,
                itemForItemIdentifier: MainWindowToolbar.saveChanges,
                willBeInsertedIntoToolbar: true
            )
        )

        coordinator.toolbarState.pendingChange = .data
        coordinator.toolbarState.pendingChangeCount = 3
        item.validate()
        #expect(item.title == "Save 3 Changes")
        #expect(item.label == String(localized: "Save Changes"))

        coordinator.toolbarState.pendingChangeCount = 1
        item.validate()
        #expect(item.title == "Save 1 Change")

        coordinator.toolbarState.pendingChangeCount = nil
        item.validate()
        #expect(item.title == String(localized: "Save Changes"))

        coordinator.toolbarState.pendingChange = nil
        item.validate()
        #expect(item.title.isEmpty, "Run is the query tab's prominent item once nothing is staged")
    }

    @Test("Run and Stop say why they are dim in their tooltips")
    func runAndStopTooltipsSayWhy() throws {
        let coordinator = MainContentCoordinator(
            connection: TestFixtures.makeConnection(database: "db_a"),
            tabManager: QueryTabManager(),
            toolbarState: ConnectionToolbarState()
        )
        defer { coordinator.teardown() }
        let owner = MainWindowToolbar()
        coordinator.tabManager.addTab()
        owner.repoint(to: coordinator)
        let run = try #require(
            owner.toolbar(owner.managedToolbar, itemForItemIdentifier: MainWindowToolbar.run, willBeInsertedIntoToolbar: true)
        )
        let stop = try #require(
            owner.toolbar(owner.managedToolbar, itemForItemIdentifier: MainWindowToolbar.stop, willBeInsertedIntoToolbar: true)
        )
        let runBase = owner.shortcutHint(for: MainWindowToolbar.run)

        run.validate()
        #expect(run.toolTip == runBase + "\n" + String(localized: "There is nothing to run yet."))

        coordinator.toolbarState.hasQueryText = true
        run.validate()
        #expect(run.toolTip == runBase + "\n" + String(localized: "This connection is not available."))

        stop.validate()
        #expect(stop.toolTip == owner.shortcutHint(for: MainWindowToolbar.stop))
    }

    @Test("Filter and Results help tags name what a click does now, with the key")
    func showHideHelpTagsFollowTheState() throws {
        let owner = MainWindowToolbar()
        let keyboard = AppSettingsManager.shared.keyboard
        var shown = false
        let tag = owner.showHideToolTip(
            shortcut: .toggleFilters,
            show: String(localized: "Show the filter bar"),
            hide: String(localized: "Hide the filter bar")
        ) { shown }

        #expect(tag() == keyboard.shortcutHint(String(localized: "Show the filter bar"), for: .toggleFilters))
        shown = true
        #expect(tag() == keyboard.shortcutHint(String(localized: "Hide the filter bar"), for: .toggleFilters))

        for identifier in [MainWindowToolbar.filter, MainWindowToolbar.results] {
            let item = try #require(
                owner.toolbar(owner.managedToolbar, itemForItemIdentifier: identifier, willBeInsertedIntoToolbar: true)
            )
            item.validate()
            #expect(item.toolTip?.hasPrefix(String(localized: "Show the")) == true, "\(identifier.rawValue)")
        }
    }

    @Test("Every default command's help tag starts with a verb rather than repeating its label")
    func helpTagsAreVerbFirst() throws {
        let owner = MainWindowToolbar()
        let verbs = ["Show", "Hide", "Run", "Stop", "Open", "Add", "Export", "Import", "Reload", "Restore"]
        let identifiers = [
            MainWindowToolbar.filter, MainWindowToolbar.results, MainWindowToolbar.run, MainWindowToolbar.stop,
            MainWindowToolbar.newTab, MainWindowToolbar.quickSwitcher, MainWindowToolbar.refresh,
            MainWindowToolbar.addRow, MainWindowToolbar.exportTables, MainWindowToolbar.importTables,
        ]
        for identifier in identifiers {
            let item = try #require(
                owner.toolbar(owner.managedToolbar, itemForItemIdentifier: identifier, willBeInsertedIntoToolbar: true)
            )
            item.validate()
            let tip = try #require(item.toolTip)
            #expect(verbs.contains { tip.hasPrefix($0 + " ") }, "\(identifier.rawValue): \(tip)")
            #expect(tip != item.label)
        }
    }

    // Measured on macOS 27: an autosaved display mode is restored after `init`, so this default never overrules a reader.
    // A private identifier, switched off after: the test host shares the app's real defaults domain.
    @Test("A new toolbar is icon-only, and the user can still change it")
    func displayModeDefaultsToIconOnly() {
        let toolbar = ContextValidatedToolbar(identifier: "com.TablePro.tests.displayMode.\(UUID().uuidString)")
        let owner = MainWindowToolbar(managedToolbar: toolbar, autosaves: true)
        defer { toolbar.autosavesConfiguration = false }
        #expect(owner.managedToolbar.displayMode == .iconOnly)
        #expect(owner.managedToolbar.autosavesConfiguration)
        #expect(owner.managedToolbar.allowsUserCustomization)
    }

    // HIG: "Make every toolbar item available as a command in the menu bar." A collapsed sidebar takes its navigator bar
    // with it, so the menu bar keeps every navigator reachable.
    @Test("Every sidebar navigator is a menu-bar command")
    func relocatedCommandsReachTheMenuBar() {
        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        var found: Set<Selector> = []
        collectSelectors(from: menu, into: &found)

        let relocated: [Selector] = [
            #selector(MainSplitViewController.showObjectsNavigator(_:)),
            #selector(MainSplitViewController.showQueriesNavigator(_:)),
            #selector(MainSplitViewController.showHistoryNavigator(_:)),
            #selector(MainSplitViewController.showSearchNavigator(_:)),
        ]
        for selector in relocated {
            #expect(found.contains(selector), "\(NSStringFromSelector(selector)) has no menu-bar command")
        }
    }

    // Import Data… takes the driver's first format; the per-format list sits right under it, filled by one class.
    @Test("File > Import offers the command and, right under it, the list of formats")
    func fileImportOffersTheFormatList() throws {
        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        let file = try #require(menu.items.first { $0.submenu?.title == String(localized: "File") }?.submenu)
        let importMenu = try #require(file.items.first { $0.title == String(localized: "Import") }?.submenu)
        let leaf = try #require(importMenu.items.first { $0.title == String(localized: "Import Data…") })
        let list = try #require(importMenu.items.first { $0.title == String(localized: "Import Data From") })

        #expect(leaf.action == #selector(MainSplitViewController.importData(_:)))
        #expect(leaf.submenu == nil)
        #expect(list.submenu?.delegate is ImportFormatMenuDelegate)
        #expect(importMenu.index(of: list) == importMenu.index(of: leaf) + 1)
    }

    // A short list would strip a level from the only menu-bar route to it: the four choices and the switch reach all six.
    @Test("The Safe Mode submenu offers every choice and the every-statement switch")
    func safeModeSubmenuOffersEveryLevel() throws {
        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        let database = try #require(menu.items.first { $0.submenu?.title == String(localized: "Database") }?.submenu)
        let safeMode = try #require(
            database.items.first { $0.title == String(localized: "Safe Mode") }?.submenu
        )

        safeMode.delegate?.menuNeedsUpdate?(safeMode)

        let action = #selector(MainSplitViewController.setSafeModeLevel(_:))
        #expect(safeMode.items.filter { $0.action == action }.count == SafeModeTile.allCases.count + 1)
    }

    // A delegate that clears the menu on open destroys what was added at build time; a check of the built menu missed it.
    @Test("The Schema submenu still offers its switcher after the delegate fills it")
    func schemaSubmenuSurvivesItsDelegate() throws {
        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        let database = try #require(menu.items.first { $0.submenu?.title == String(localized: "Database") }?.submenu)
        let schema = try #require(
            database.items.first { $0.title == String(localized: "Schema") }?.submenu
        )

        schema.delegate?.menuNeedsUpdate?(schema)

        #expect(
            schema.items.contains { $0.action == #selector(MainSplitViewController.openSchemaSwitcher(_:)) },
            "the switcher command has to survive menuNeedsUpdate"
        )
    }

    @Test("The relocated commands' submenus have a delegate to fill them")
    func dynamicSubmenusHaveDelegates() throws {
        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        let database = try #require(menu.items.first { $0.submenu?.title == String(localized: "Database") }?.submenu)

        let server = try #require(database.items.first { $0.title == String(localized: "Server") }?.submenu)
        for (title, parent) in [(String(localized: "Safe Mode"), database), (String(localized: "Session Context"), server)] {
            let submenu = try #require(parent.items.first { $0.title == title }?.submenu, "\(title)")
            #expect(submenu.delegate != nil, "\(title) needs a delegate to fill it")
        }
    }

    private func collectSelectors(from menu: NSMenu, into found: inout Set<Selector>) {
        for item in menu.items {
            if let action = item.action { found.insert(action) }
            if let submenu = item.submenu { collectSelectors(from: submenu, into: &found) }
        }
    }
}

// The connection, the database and the schema are each named once: the subtitle, then the activity area's two menus.
@MainActor
struct MainWindowToolbarSingleSourceTests {
    // Other… goes through the responder chain, so the window's validation gates it like the menu command; the chip that
    // once opened the chooser on its own capability alone reached a session the health monitor had given up on.
    @Test("The activity area's Other… entries are the menu-bar commands, untargeted")
    func choosersHaveOneGate() {
        let database = NSMenu()
        ActivityDatabaseMenuDelegate().menuNeedsUpdate(database)
        let schema = NSMenu()
        ActivitySchemaMenuDelegate().menuNeedsUpdate(schema)

        #expect(database.items.last?.action == #selector(MainSplitViewController.openContainerSwitcher(_:)))
        #expect(schema.items.last?.action == #selector(MainSplitViewController.openSchemaSwitcher(_:)))
        for item in database.items + schema.items where !item.isSeparatorItem {
            #expect(item.target == nil, "\(item.title) must reach the window through the responder chain")
        }
        let owner = MainWindowToolbar()
        let openers = MainWindowToolbar.allowedItemIdentifiers
            .compactMap { owner.toolbar(owner.managedToolbar, itemForItemIdentifier: $0, willBeInsertedIntoToolbar: true) }
            .filter { $0.action == #selector(MainSplitViewController.openContainerSwitcher(_:)) }
        #expect(openers.isEmpty, "No toolbar button opens the chooser past the menu")
    }

    @Test("The subtitle names the connection and its database, and the title the tab")
    func subtitleNamesTheConnection() {
        let resolved = WindowTitleResolver.resolveWindow(
            pane: .content,
            connection: TestFixtures.makeConnection(name: "Shop (local)", database: "myapp", type: .postgresql),
            databaseName: "main",
            tab: nil,
            hasTabs: true,
            queryLanguageName: "SQL"
        )
        #expect(resolved.subtitle == "Shop (local), main")
        #expect(resolved.title != "Shop (local)")
    }

    // The palette and the overflow menu show the label; without one an item is a blank tile.
    @Test("Every item carries a palette-visible label")
    func everyItemHasALabel() {
        let owner = MainWindowToolbar()
        let labels = MainWindowToolbar.allowedItemIdentifiers
            .compactMap {
                owner.toolbar(owner.managedToolbar, itemForItemIdentifier: $0, willBeInsertedIntoToolbar: true)
            }
            .map(\.label)

        for label in labels {
            #expect(!label.isEmpty, "every item needs a palette-visible label")
        }
    }
}
