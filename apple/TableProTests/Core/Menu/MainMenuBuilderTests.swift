//
//  MainMenuBuilderTests.swift
//  TableProTests
//
//  Unique titles (App Shortcuts bind an exact title) and key equivalents (AppKit blanks the loser of a shared combo).
//

import AppKit
import Carbon.HIToolbox
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
private func buildMenu(_ keyboard: KeyboardSettings = KeyboardSettings(), modules: Set<AppModule> = []) -> NSMenu {
    MainMenuBuilder.build(keyboard: keyboard, modules: modules).bar
}

private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
    menu.items.flatMap { item -> [NSMenuItem] in
        guard let submenu = item.submenu else { return [item] }
        return [item] + flatten(submenu)
    }
}

@MainActor
struct MainMenuStructureTests {
    @Test("What's New stays reachable from Help without an active connection")
    func changelogIsReachable() throws {
        let help = try #require(buildMenu().items.first { $0.title == String(localized: "Help") }?.submenu)
        let item = try #require(help.items.first { $0.title == String(localized: "What's New") })
        #expect(item.action == #selector(AppDelegate.openChangelog(_:)))
        #expect(item.target == nil)
        #expect(item.keyEquivalent.isEmpty)
        #expect(AppDelegate().validateMenuItem(item))
        #expect(MainMenuLink.changelog == "https://docs.tablepro.app/changelog")
    }

    @Test("Help holds getting started, the documentation, setup, the sample, shortcuts and the issue tracker, and nothing else")
    func helpMenuContents() throws {
        let help = try #require(buildMenu().items.first { $0.title == String(localized: "Help") }?.submenu)
        let entries = help.items.filter { !$0.isSeparatorItem }
        #expect(entries.map(\.title) == [
            String(localized: "Getting Started"),
            String(localized: "Documentation"),
            String(localized: "What's New"),
            String(localized: "Set Up TablePro…"),
            String(localized: "Open Sample Database"),
            String(localized: "Keyboard Shortcuts"),
            String(localized: "Report an Issue")
        ])
        #expect(entries.map(\.action) == [
            #selector(AppDelegate.openGettingStarted(_:)),
            #selector(AppDelegate.openDocumentation(_:)),
            #selector(AppDelegate.openChangelog(_:)),
            #selector(AppDelegate.showSetupGuide(_:)),
            #selector(AppDelegate.openSampleDatabase(_:)),
            #selector(AppDelegate.showKeyboardShortcuts(_:)),
            #selector(AppDelegate.reportAnIssue(_:))
        ])
        #expect(entries.allSatisfy { $0.target == nil && $0.keyEquivalent.isEmpty })
    }

    @Test("Getting Started opens the Quickstart page of the docs")
    func gettingStartedOpensQuickstart() throws {
        let help = try #require(buildMenu().items.first { $0.title == String(localized: "Help") }?.submenu)
        let item = try #require(help.items.first { $0.action == #selector(AppDelegate.openGettingStarted(_:)) })
        #expect(help.items.first == item)
        #expect(AppDelegate().validateMenuItem(item))
        #expect(MainMenuLink.gettingStarted == "https://docs.tablepro.app/quickstart")
    }

    @Test("The app menu offers Support TablePro right after Settings, under one title for everyone")
    func supportItemFollowsSettings() throws {
        let app = try #require(buildMenu().items.first { $0.title == "TablePro" }?.submenu)
        let index = try #require(app.items.firstIndex { $0.action == #selector(AppDelegate.showSupport(_:)) })
        let item = app.items[index]
        #expect(app.items[index - 1].action == #selector(AppDelegate.openSettings(_:)))
        #expect(item.target == nil)
        #expect(item.keyEquivalent.isEmpty)
        #expect(AppDelegate().validateMenuItem(item))
        // Read after validation, which retitled the Help item this replaced.
        #expect(item.title == String(localized: "Support TablePro"))
    }

    @Test("The About panel's credits link Website, GitHub, Documentation, Sponsor and Acknowledgements")
    func aboutCreditsLinks() throws {
        let credits = AboutPanelCredits.attributedString()
        var links: [String: URL] = [:]
        credits.enumerateAttribute(.link, in: NSRange(location: 0, length: credits.length)) { value, range, _ in
            guard let url = value as? URL else { return }
            links[(credits.string as NSString).substring(with: range)] = url
        }
        #expect(links[String(localized: "Website")]?.absoluteString == MainMenuLink.website)
        #expect(links["GitHub"]?.absoluteString == MainMenuLink.repository)
        #expect(links[String(localized: "Documentation")]?.absoluteString == MainMenuLink.documentation)
        #expect(links[String(localized: "Sponsor")] != nil)
        #expect(links[String(localized: "Acknowledgements")]?.absoluteString == MainMenuLink.acknowledgements)
        let link = try #require(URL(string: MainMenuLink.acknowledgements))
        guard case .success(.showAcknowledgements) = DeeplinkParser.parse(link) else {
            Issue.record("The Acknowledgements link must open the acknowledgements window")
            return
        }
    }

    @Test("The app menu opens MCP Activity without an active connection")
    func mcpActivityIsReachable() throws {
        let app = try #require(buildMenu().items.first { $0.title == "TablePro" }?.submenu)
        let item = try #require(app.items.first { $0.title == String(localized: "MCP Activity…") })
        #expect(item.action == #selector(AppDelegate.openMCPActivity(_:)))
        #expect(item.target == nil)
        #expect(item.keyEquivalent.isEmpty)
        #expect(AppDelegate().validateMenuItem(item))
    }

    @Test("The bar holds ten menus in the HIG order, the app's own between View and Window")
    func topLevelOrder() {
        let titles = buildMenu().items.map(\.title)
        #expect(titles == [
            "TablePro",
            String(localized: "File"),
            EditMenuBuilder.title,
            ViewMenuBuilder.title,
            NavigateMenuBuilder.title,
            String(localized: "Query"),
            DataMenuBuilder.title,
            String(localized: "Database"),
            String(localized: "Window"),
            String(localized: "Help")
        ])
    }

    @Test("Custom menus sit between View and Window")
    func customMenuPlacement() throws {
        let titles = buildMenu().items.map(\.title)
        let view = try #require(titles.firstIndex(of: ViewMenuBuilder.title))
        let window = try #require(titles.firstIndex(of: String(localized: "Window")))
        for custom in [NavigateMenuBuilder.title, String(localized: "Query"), DataMenuBuilder.title, String(localized: "Database")] {
            let index = try #require(titles.firstIndex(of: custom))
            #expect(view < index && index < window, "\(custom)")
        }
    }

    @Test("Edit Document sits just above Insert Document in the Data menu")
    func documentCommandsOrder() throws {
        let data = try #require(buildMenu().items.first { $0.title == DataMenuBuilder.title }?.submenu)
        let titles = data.items.map(\.title)
        let editIndex = try #require(titles.firstIndex(of: String(localized: "Edit Document…")))
        let insertIndex = try #require(titles.firstIndex(of: String(localized: "Insert Document…")))
        #expect(editIndex + 1 == insertIndex)
        #expect(data.items[editIndex].action == #selector(MainSplitViewController.editDocument(_:)))
    }

    @Test("File's dump group holds Back Up Database and Restore Database and nothing else")
    func fileDumpGroupHoldsOnlyClientSideDumps() throws {
        let file = try #require(buildMenu().items.first { $0.title == String(localized: "File") }?.submenu)
        let start = try #require(file.items.firstIndex {
            $0.action == #selector(MainSplitViewController.backupDatabase(_:))
        })
        let group = file.items[start...].prefix { !$0.isSeparatorItem }
        #expect(group.map(\.action) == [
            #selector(MainSplitViewController.backupDatabase(_:)),
            #selector(MainSplitViewController.restoreDatabase(_:))
        ])
    }

    @Test("File carries Copy Path and Copy Relative Path for the Favorites list to answer")
    func fileMenuCopiesLinkedPaths() throws {
        let file = try #require(buildMenu().items.first { $0.title == String(localized: "File") }?.submenu)
        let copyPath = try #require(file.items.first { $0.title == String(localized: "Copy Path") })
        let copyRelativePath = try #require(file.items.first { $0.title == String(localized: "Copy Relative Path") })
        let index = try #require(file.items.firstIndex(of: copyPath))

        #expect(file.items[index + 1] === copyRelativePath)
        #expect(copyPath.action == #selector(FavoritesNSOutlineView.copyPath(_:)))
        #expect(copyRelativePath.action == #selector(FavoritesNSOutlineView.copyRelativePath(_:)))
        #expect(copyPath.target == nil)
        #expect(copyRelativePath.target == nil)
        #expect(copyPath.keyEquivalent == "c")
        #expect(copyPath.keyEquivalentModifierMask == [.command, .shift, .option])
        #expect(copyRelativePath.keyEquivalent.isEmpty)
    }

    @Test("No two menu items share a title")
    func titlesAreUnique() {
        let titles = flatten(buildMenu())
            .filter { !$0.isSeparatorItem && $0.submenu == nil }
            .map(\.title)
        let duplicates = Dictionary(grouping: titles, by: { $0 }).filter { $0.value.count > 1 }.keys
        #expect(duplicates.isEmpty, "Duplicate menu titles break System Settings shortcut binding: \(duplicates)")
    }

    @Test("No two menu items claim the same key equivalent")
    func keyEquivalentsAreUnique() {
        let bound = flatten(buildMenu())
            .filter { !$0.keyEquivalent.isEmpty }
            .map { "\($0.keyEquivalentModifierMask.rawValue)-\($0.keyEquivalent)" }
        let duplicates = Dictionary(grouping: bound, by: { $0 }).filter { $0.value.count > 1 }.keys
        #expect(duplicates.isEmpty, "AppKit blanks the loser when two items claim one combo: \(duplicates)")
    }

    // Only reservedAppShortcuts tells the recorder a hardcoded combo is taken; unreserved, AppKit blanks the user's binding.
    @Test("Every hardcoded menu key equivalent is reserved against user binding")
    func hardcodedKeyEquivalentsAreReserved() {
        func canonical(_ key: BoundKey) -> String? {
            key.menuKeyEquivalent.map { "\(key.modifierFlags.rawValue)-\($0)" }
        }

        let keyboard = KeyboardSettings()
        let customizable = Set(ShortcutAction.allCases.compactMap { keyboard.shortcut(for: $0).flatMap(canonical) })
        let reserved = Set(ShortcutAction.reservedAppShortcuts.compactMap { canonical($0.key) })

        let hardcoded = flatten(buildMenu())
            .filter { !$0.keyEquivalent.isEmpty }
            .map { (combo: "\($0.keyEquivalentModifierMask.rawValue)-\($0.keyEquivalent)", title: $0.title) }
            .filter { !customizable.contains($0.combo) }
        #expect(!hardcoded.isEmpty, "Found no hardcoded menu shortcuts, so this guard would pass vacuously")

        let unreserved = hardcoded.filter { !reserved.contains($0.combo) }.map(\.title)
        #expect(unreserved.isEmpty, "Hardcoded menu shortcuts missing from reservedAppShortcuts: \(unreserved)")
    }

    @Test("Every menu item carries an action")
    func everyItemHasAnAction() {
        let dead = flatten(buildMenu())
            .filter { !$0.isSeparatorItem && $0.submenu == nil && $0.action == nil }
            .map(\.title)
        #expect(dead.isEmpty, "Items without an action can never enable: \(dead)")
    }

    // Leaf commands only: AppKit points a submenu container at its own submenuAction:.
    @Test("Every authored command leaves its target nil so the responder chain resolves it")
    func targetsAreNil() {
        let targeted = buildMenu().items
            .compactMap(\.submenu)
            .flatMap(flatten)
            .filter { !$0.isSeparatorItem && $0.submenu == nil && $0.target != nil }
            .map(\.title)
        #expect(targeted.isEmpty, "A fixed target bypasses responder-chain validation: \(targeted)")
    }
}

@MainActor
struct MainMenuShortcutCoverageTests {
    // Every module on: a module's actions have menu items only while it is.
    @Test("Every customizable action reaches exactly one menu item")
    func everyShortcutActionIsReachable() {
        let identifiers = flatten(buildMenu(modules: Set(AppModule.allCases))).compactMap(\.identifier?.rawValue)
        for action in ShortcutAction.allCases {
            let expected = MenuItemFactory.identifier(for: action).rawValue
            let matches = identifiers.filter { $0 == expected }.count
            #expect(matches == 1, "\(action.rawValue) is bound to \(matches) menu items, expected 1")
        }
    }

    @Test("A rebound shortcut reaches the built menu")
    func reboundShortcutApplies() {
        let menu = buildMenu()
        var keyboard = KeyboardSettings()
        keyboard.shortcuts[ShortcutAction.executeQuery.rawValue] = .character("j", command: true, shift: true)
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)

        let target = MenuItemFactory.identifier(for: .executeQuery)
        let item = flatten(menu).first { $0.identifier == target }
        #expect(item?.keyEquivalent == "j")
        #expect(item?.keyEquivalentModifierMask == [.command, .shift])
    }

    @Test("Close Connection and Disconnect carry their shortcuts and follow a rebinding", arguments: [
        (ShortcutAction.closeConnection, #selector(MainSplitViewController.closeConnection(_:)), "w", NSEvent.ModifierFlags([.command, .control])),
        (ShortcutAction.disconnect, #selector(MainSplitViewController.requestDisconnect), ".", NSEvent.ModifierFlags([.command, .option])),
    ])
    func connectionEndingShortcuts(
        action: ShortcutAction,
        selector: Selector,
        key: String,
        modifiers: NSEvent.ModifierFlags
    ) throws {
        let menu = buildMenu()
        let item = try #require(flatten(menu).first { $0.identifier == MenuItemFactory.identifier(for: action) })
        #expect(item.action == selector)
        #expect(item.keyEquivalent == key)
        #expect(item.keyEquivalentModifierMask == modifiers)

        var keyboard = KeyboardSettings()
        keyboard.setShortcut(.character("k", command: true, option: true, control: true), for: action)
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)
        #expect(item.keyEquivalent == "k")
        #expect(item.keyEquivalentModifierMask == [.command, .option, .control])
    }

    // Cmd+Option+F is Apple's Find and Replace key, so the filter bar moved off it.
    @Test("The find keys are Apple's and the filter bar sits beside them")
    func findAndFilterDefaultsHold() {
        #expect(KeyboardSettings.defaultShortcuts[.find] == .character("f", command: true))
        #expect(KeyboardSettings.defaultShortcuts[.findAndReplace] == .character("f", command: true, option: true))
        #expect(KeyboardSettings.defaultShortcuts[.findNext] == .character("g", command: true))
        #expect(KeyboardSettings.defaultShortcuts[.findPrevious] == .character("g", command: true, shift: true))
        #expect(KeyboardSettings.defaultShortcuts[.useSelectionForFind] == .character("e", command: true))
        #expect(KeyboardSettings.defaultShortcuts[.toggleFilters] == .character("f", command: true, shift: true))
        #expect(
            KeyboardSettings.defaultShortcuts[.focusSidebarSearch]
                == .character("f", command: true, option: true, control: true)
        )
    }

    @Test("Cmd+F is customizable rather than reserved")
    func commandFIsNoLongerReserved() {
        let commandF = BoundKey.character("f", command: true)
        #expect(!ShortcutAction.reservedAppShortcuts.contains { $0.key == commandF })
        #expect(!ShortcutAction.editorBuiltIns.contains { $0.key == commandF })
        #expect(ShortcutAction.reservedConflict(for: commandF, context: .dataGrid) == nil)
        #expect(ShortcutAction.reservedConflict(for: commandF, context: .editor) == nil)
    }

    @Test("Cmd+F for the filter bar is no longer refused outright, only reported against Find")
    func recorderReportsFindRatherThanRefusingCommandF() {
        let commandF = BoundKey.character("f", command: true)
        #expect(ShortcutAction.reservedConflict(for: commandF, context: ShortcutAction.toggleFilters.context) == nil)
        #expect(KeyboardSettings.default.findConflict(for: commandF, excluding: .toggleFilters) == .find)
    }

    @Test("Cmd+F parked on Find Next is still reported against a later claim from the filter bar")
    func commandFOnFindNextStillConflictsWithFilterBar() {
        let commandF = BoundKey.character("f", command: true)
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(commandF, for: .findNext)

        #expect(keyboard.findConflict(for: commandF, excluding: .toggleFilters) == .findNext)
        #expect(keyboard.findConflict(for: commandF, excluding: .find) == .findNext)
    }

    @Test("A grid binding conflicts with Find Next, which owns a window-wide key equivalent")
    func gridBindingConflictsWithFindNext() {
        let commandG = BoundKey.character("g", command: true)
        #expect(KeyboardSettings.defaultShortcuts[.findNext] == commandG)
        #expect(KeyboardSettings.default.findConflict(for: commandG, excluding: .nextPage) == .findNext)
    }

    @Test("Every find command shares one context so none can be shadowed by a grid binding")
    func findCommandsAreGlobal() {
        #expect(ShortcutAction.find.context == .global)
        #expect(ShortcutAction.findNext.context == .global)
        #expect(ShortcutAction.findPrevious.context == .global)
    }

    @Test("Reassigning Cmd+F leaves Find on its default so it recovers when the filter bar moves back")
    func reassigningCommandFDoesNotStrandFind() {
        var keyboard = KeyboardSettings()
        #expect(!keyboard.isCustomized(.find))

        keyboard.setShortcut(.character("f", command: true), for: .toggleFilters)
        #expect(keyboard.shortcut(for: .find) == nil)
        #expect(!keyboard.isCustomized(.find))

        keyboard.setShortcut(.character("f", command: true, option: true), for: .toggleFilters)
        #expect(keyboard.shortcut(for: .find) == .character("f", command: true))
    }

    @Test("Find yields Cmd+F to a user-bound filter bar instead of sharing it")
    func findYieldsCommandFToFilterBar() {
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(.character("f", command: true), for: .toggleFilters)

        #expect(keyboard.shortcut(for: .find) == nil)
        #expect(keyboard.shortcut(for: .toggleFilters) == .character("f", command: true))

        let menu = buildMenu()
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)
        let claimants = flatten(menu).filter {
            $0.keyEquivalent == "f" && $0.keyEquivalentModifierMask == [.command]
        }
        #expect(claimants.count == 1)
        #expect(claimants.first?.identifier == MenuItemFactory.identifier(for: .toggleFilters))
    }

    @Test("Find… carries no hardcoded key equivalent")
    func findMenuItemFollowsKeyboardSettings() {
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(.character("f", command: true, shift: true), for: .find)

        let menu = buildMenu()
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)
        let item = flatten(menu).first { $0.identifier == MenuItemFactory.identifier(for: .find) }
        #expect(item?.keyEquivalent == "f")
        #expect(item?.keyEquivalentModifierMask == [.command, .shift])
    }

    // Each was pointer-only before: an Edit item with no action id, an assistant button.
    private static let displacedCommands: [(action: ShortcutAction, title: String)] = [
        (.restorePreviousValues, String(localized: "Restore Previous Values…")),
        (.newAIConversation, String(localized: "New Conversation")),
    ]

    @Test("Each newly rebindable command is stamped on the menu item that runs it")
    func displacedCommandsReachTheirMenuItem() {
        let items = flatten(buildMenu())
        for command in Self.displacedCommands {
            let matches = items.filter { $0.identifier == MenuItemFactory.identifier(for: command.action) }
            #expect(matches.count == 1, "\(command.action.rawValue) is on \(matches.count) items, expected 1")
            #expect(matches.first?.title == command.title, "\(command.action.rawValue) is on the wrong item")
        }
    }

    // Unbound on purpose: every reasonable combo is taken, and displacing a shipped default is worse than an unassigned row.
    @Test("Each newly rebindable command ships with no key equivalent of its own")
    func displacedCommandsShipUnbound() {
        let items = flatten(buildMenu())
        for command in Self.displacedCommands {
            #expect(KeyboardSettings.defaultShortcuts[command.action] == nil, "\(command.action.rawValue)")
            let item = items.first { $0.identifier == MenuItemFactory.identifier(for: command.action) }
            #expect(item?.keyEquivalent.isEmpty == true, "\(command.action.rawValue) arrived with a binding")
        }
    }

    // Settings lists actions by this name, so two sharing one would be indistinguishable rows.
    @Test("No two actions share a display name")
    func displayNamesAreUnique() {
        let names = ShortcutAction.allCases.map(\.displayName)
        let duplicates = Dictionary(grouping: names, by: { $0 }).filter { $0.value.count > 1 }.keys
        #expect(duplicates.isEmpty, "Two shortcut actions share a name in Settings: \(duplicates)")
    }

    @Test("Jump to Column… sits in the Navigate menu on Cmd+Shift+J")
    func jumpToColumnLivesInNavigate() {
        let navigate = buildMenu().items.first { $0.title == NavigateMenuBuilder.title }?.submenu
        let item = navigate?.items.first { $0.identifier == MenuItemFactory.identifier(for: .jumpToColumn) }

        #expect(item?.title == String(localized: "Jump to Column…"))
        #expect(item?.action == #selector(MainSplitViewController.jumpToColumn(_:)))
        #expect(item?.keyEquivalent == "j")
        #expect(item?.keyEquivalentModifierMask == [.command, .shift])
    }

    @Test("Export Results… sits in File > Export on Option-Shift-Command-E")
    func exportResultsLivesUnderExport() {
        let file = buildMenu().items.first { $0.title == String(localized: "File") }?.submenu
        let export = file?.items.first { $0.title == String(localized: "Export") }?.submenu
        let item = export?.items.first { $0.identifier == MenuItemFactory.identifier(for: .exportResults) }

        #expect(item?.title == String(localized: "Export Results…"))
        #expect(item?.action == #selector(MainSplitViewController.exportQueryResults(_:)))
        #expect(item?.keyEquivalent == "e")
        #expect(item?.keyEquivalentModifierMask == [.command, .shift, .option])
    }

    @Test("A rebound Export Results reaches its menu item")
    func reboundExportResultsApplies() {
        let menu = buildMenu()
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(.character("r", command: true, shift: true, option: true), for: .exportResults)
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)

        let item = flatten(menu).first { $0.identifier == MenuItemFactory.identifier(for: .exportResults) }
        #expect(item?.keyEquivalent == "r")
        #expect(item?.keyEquivalentModifierMask == [.command, .shift, .option])
    }
}

extension GlobalStateSuites {
    @MainActor
    struct KeyboardLayoutMenuTests {
        // Swaps the process-wide layout through the entry the input source observer calls, never by posting its distributed notification.
        @Test(
            "After a switch to German a recorded key shows the letter it types there, and Undo keeps Z",
            .enabled("Needs the German layout installed") {
                await InstalledKeyboardLayout.isInstalled(InstalledKeyboardLayout.german)
            }
        )
        func layoutSwitchReachesTheMenu() throws {
            let german = try #require(InstalledKeyboardLayout.source(InstalledKeyboardLayout.german))
            let selected = try #require(KeyboardLayout.selectedInputSource())
            defer { KeyboardLayout.select(selected) }

            let menu = buildMenu()
            var keyboard = KeyboardSettings()
            keyboard.setShortcut(
                BoundKey(keyCode: KeyCode.z.rawValue, command: true, option: true, control: true),
                for: .commitTransaction
            )
            KeyboardLayout.select(german)
            MainMenuBuilder.syncKeyEquivalents(keyboard: keyboard, actions: nil, to: menu)

            let items = flatten(menu)
            let commit = try #require(items.first { $0.identifier == MenuItemFactory.identifier(for: .commitTransaction) })
            #expect(commit.keyEquivalent == "y")
            #expect(commit.keyEquivalentModifierMask == [.command, .option, .control])
            #expect(!commit.allowsAutomaticKeyEquivalentLocalization)

            let undo = try #require(items.first { $0.identifier == MenuItemFactory.identifier(for: .undo) })
            #expect(undo.keyEquivalent == "z")
            #expect(undo.keyEquivalentModifierMask == .command)
            #expect(!undo.allowsAutomaticKeyEquivalentLocalization)
            #expect(KeyboardSettings.defaultShortcuts[.undo] == BoundKey(keyCode: KeyCode.y.rawValue, command: true))
            #expect(!KeyboardLayout.select(german))
        }
    }
}

// The Assistant's conversation commands live under Query; File > Session went with the window's Agent mode.
@MainActor
struct QueryAssistantMenuTests {
    private func assistantMenu() -> NSMenu? {
        buildMenu().items.first { $0.title == String(localized: "Query") }?
            .submenu?.items.first { $0.title == String(localized: "Assistant") }?
            .submenu
    }

    @Test("The submenu carries the conversation commands, then the query commands")
    func assistantMenuOrder() throws {
        let titles = try #require(assistantMenu()).items.map(\.title)
        #expect(titles == [
            String(localized: "New Conversation"),
            String(localized: "Conversation History"),
            String(localized: "Delete Conversation…"),
            String(localized: "Clear Recents…"),
            "",
            String(localized: "Review with AI"),
            String(localized: "Explain with AI"),
            String(localized: "Optimize with AI"),
        ])
    }

    @Test("File has no Session submenu and View has no Mode submenu")
    func agentModeMenusAreGone() {
        let menu = buildMenu()
        let file = menu.items.first { $0.title == String(localized: "File") }?.submenu
        let view = menu.items.first { $0.title == String(localized: "View") }?.submenu
        #expect(file?.items.contains { $0.title == String(localized: "Session") } == false)
        #expect(view?.items.contains { $0.title == String(localized: "Mode") } == false)
    }

    // The list rows are exempt: AppKit points a submenu container at its own submenuAction:, and the delegate builds the rows.
    @Test("Every leaf carries an action and leaves its target nil")
    func everyLeafIsACommand() throws {
        let leaves = try #require(assistantMenu()).items.filter { !$0.isSeparatorItem && $0.submenu == nil }
        #expect(leaves.count == 6)
        for leaf in leaves {
            #expect(leaf.action != nil, "\(leaf.title) can never enable")
            #expect(leaf.target == nil, "\(leaf.title) bypasses responder-chain validation")
        }
    }

    @Test("Conversation History fills itself when it opens")
    func historyIsDelegateDriven() throws {
        let submenu = try #require(
            assistantMenu()?.items.first { $0.title == String(localized: "Conversation History") }?.submenu
        )
        #expect(submenu.delegate != nil, "The set changes while the menu is closed, so it is built on open")
        #expect(submenu.items.isEmpty, "The list is filled when it opens, not at build time")
    }

    // AIChatViewModel and AgentSessionRegistry aren't responders; a command named on either reaches nothing and draws dead.
    @Test("Each command reaches the window rather than a view model nothing can resolve")
    func everyCommandIsAWindowSelector() throws {
        var actions = try #require(assistantMenu()).items
            .filter { $0.submenu == nil }
            .compactMap(\.action)
        #expect(actions.count == 6)
        actions.append(ConversationHistoryMenuDelegate.action)
        for action in actions {
            #expect(
                MainSplitViewController.instancesRespond(to: action),
                "\(NSStringFromSelector(action)) reaches nothing, so AppKit draws it dead"
            )
        }
    }
}

@MainActor
struct MainMenuValidationTests {
    private func enabled(_ selector: Selector, _ context: MenuValidationContext) -> Bool {
        MainSplitViewController.isEnabled(selector, context: context)
    }

    @Test("Disconnected windows disable connection-scoped commands")
    func disconnectedDisablesCommands() {
        let context = MenuValidationContext()
        #expect(!enabled(#selector(MainSplitViewController.executeQuery(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.refreshDatabase(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.exportTables(_:)), context))
    }

    @Test("Back and Forward need a connection and a history of their own")
    func backAndForwardNeedTheirOwnHistory() {
        var context = MenuValidationContext()
        context.canNavigateBack = true
        context.canNavigateForward = true
        #expect(!enabled(#selector(MainSplitViewController.navigateBack(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.navigateForward(_:)), context))

        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.navigateBack(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.navigateForward(_:)), context))

        context.canNavigateBack = false
        #expect(!enabled(#selector(MainSplitViewController.navigateBack(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.navigateForward(_:)), context))
    }

    @Test("Execute needs both a connection and query text")
    func executeNeedsQueryText() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.executeQuery(_:)), context))
        context.hasQueryText = true
        #expect(enabled(#selector(MainSplitViewController.executeQuery(_:)), context))
    }

    // Redis declares no plan; validating on query text alone let Cmd+Option+E run a DEBUG OBJECT the server refuses.
    @Test("Explain Query needs an engine that declares a plan")
    func explainNeedsADeclaredPlan() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.hasQueryText = true
        #expect(!enabled(#selector(MainSplitViewController.explainQuery(_:)), context))
        context.supportsExplain = true
        #expect(enabled(#selector(MainSplitViewController.explainQuery(_:)), context))
    }

    @Test("Format Query needs a language that has a formatter")
    func formatNeedsAFormatter() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.hasQueryText = true
        #expect(!enabled(#selector(MainSplitViewController.formatQuery(_:)), context))
        context.supportsFormatting = true
        #expect(enabled(#selector(MainSplitViewController.formatQuery(_:)), context))
    }

    // runExplain returns at its first guard while the tab runs, so a lit item did nothing.
    @Test("Explain Query dims while the tab is running a query")
    func explainDimsWhileExecuting() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.hasQueryText = true
        context.supportsExplain = true
        context.isQueryExecuting = true
        #expect(!enabled(#selector(MainSplitViewController.explainQuery(_:)), context))
    }

    @Test("Explain Query and each Explain With variant answer the shared rule")
    func explainAgreesWithTheSharedRule() {
        let selectors = [
            #selector(MainSplitViewController.explainQuery(_:)),
            #selector(MainSplitViewController.explainQueryVariant(_:)),
        ]
        for isConnected in [true, false] {
            for hasQueryText in [true, false] {
                for isExecuting in [true, false] {
                    for supportsExplain in [true, false] {
                        var context = MenuValidationContext()
                        context.isConnected = isConnected
                        context.hasQueryText = hasQueryText
                        context.isQueryExecuting = isExecuting
                        context.supportsExplain = supportsExplain
                        let shared = QueryCommandAvailability.canExplain(
                            isConnected: isConnected,
                            hasQueryText: hasQueryText,
                            isExecuting: isExecuting,
                            supportsExplain: supportsExplain
                        )
                        for selector in selectors {
                            #expect(enabled(selector, context) == shared)
                        }
                    }
                }
            }
        }
    }

    // Formatting rewrites text the reader already has; the editor bar's Format never waited for a session.
    @Test("Format Query does not wait for a session")
    func formatIgnoresTheSession() {
        var context = MenuValidationContext()
        context.hasQueryText = true
        context.supportsFormatting = true
        #expect(enabled(#selector(MainSplitViewController.formatQuery(_:)), context))
    }

    @Test("Show Parameters needs parameters a run found in the query")
    func showParametersNeedsParameters() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.isQueryTab = true
        context.hasQueryText = true
        #expect(!enabled(#selector(MainSplitViewController.toggleQueryParameters(_:)), context))
        context.hasQueryParameters = true
        #expect(enabled(#selector(MainSplitViewController.toggleQueryParameters(_:)), context))
    }

    @Test("Explain With is always listed, and says so when there is no plan to offer")
    func explainWithIsAlwaysListed() throws {
        let query = try #require(buildMenu().items.first { $0.title == String(localized: "Query") }?.submenu)
        let explainWith = try #require(query.items.first { $0.identifier == QueryMenuBuilder.explainVariantsIdentifier })
        #expect(!explainWith.isHidden)

        let menu = NSMenu()
        ExplainVariantMenuDelegate.fill(menu, with: [])
        #expect(menu.items.count == 1)
        #expect(menu.items.first?.isEnabled == false)
    }

    @Test("Navigate previews and opens the referenced row; Query keeps folding in one submenu")
    func referenceCommandsAndFoldingHaveTheirMenus() throws {
        let menu = buildMenu()
        let navigate = try #require(menu.items.first { $0.title == NavigateMenuBuilder.title }?.submenu)
        let preview = try #require(navigate.items.first {
            $0.action == #selector(MainSplitViewController.previewFKReference(_:))
        })
        #expect(preview.title == String(localized: "Preview Referenced Row"))
        // The grid reads Space itself; as a key equivalent it would take Space from every text field.
        #expect(preview.keyEquivalent.isEmpty)
        let goTo = try #require(navigate.items.first {
            $0.action == #selector(MainSplitViewController.goToReferencedRow(_:))
        })
        #expect(goTo.title == String(localized: "Go to Referenced Row"))

        let query = try #require(menu.items.first { $0.title == String(localized: "Query") }?.submenu)
        let folding = try #require(query.items.first { $0.title == String(localized: "Code Folding") }?.submenu)
        let foldActions: [Selector?] = [
            #selector(MainSplitViewController.toggleFold(_:)),
            #selector(MainSplitViewController.foldAll(_:)),
            #selector(MainSplitViewController.unfoldAll(_:)),
        ]
        #expect(folding.items.map { $0.action } == foldActions)
        #expect(!query.items.contains { foldActions.contains($0.action) && $0.action != nil })
    }

    @Test("Data > Column holds the column header's commands")
    func dataColumnSubmenuHoldsTheHeaderCommands() throws {
        let data = try #require(buildMenu().items.first { $0.title == DataMenuBuilder.title }?.submenu)
        let column = try #require(data.items.first { $0.title == String(localized: "Column") }?.submenu)
        let expected: [Selector] = [
            #selector(DataGridViewController.selectColumnFromMenu(_:)),
            #selector(DataGridViewController.copyColumnNameFromMenu(_:)),
            #selector(DataGridViewController.copyColumnValuesFromMenu(_:)),
            #selector(DataGridViewController.fillColumnFromMenu(_:)),
            #selector(DataGridViewController.filterWithColumnFromMenu(_:)),
            #selector(DataGridViewController.filterValuesFromMenu(_:)),
            #selector(DataGridViewController.clearValueFilterFromMenu(_:)),
            #selector(DataGridViewController.clearAllValueFiltersFromMenu(_:)),
            #selector(DataGridViewController.revealMaskedValuesFromMenu(_:)),
            #selector(DataGridViewController.sizeColumnToFitFromMenu(_:)),
            #selector(DataGridViewController.sizeAllColumnsToFitFromMenu(_:)),
            #selector(DataGridViewController.hideColumnFromMenu(_:)),
            #selector(DataGridViewController.freezeColumnsFromMenu(_:)),
            #selector(DataGridViewController.unfreezeColumnsFromMenu(_:)),
        ]
        #expect(column.items.filter { !$0.isSeparatorItem && $0.submenu == nil }.compactMap { $0.action } == expected)
        let displayAs = try #require(column.items.first { $0.title == String(localized: "Display As") }?.submenu)
        #expect(displayAs.delegate is ColumnDisplayFormatMenuDelegate)
    }

    @Test("Edit > Copy Special ends with the copies a Structure list answers")
    func copySpecialHoldsTheDefinitionCopies() throws {
        let edit = try #require(buildMenu().items.first { $0.title == EditMenuBuilder.title }?.submenu)
        let copySpecial = try #require(edit.items.first { $0.title == String(localized: "Copy Special") }?.submenu)
        let last = Array(copySpecial.items.suffix(2))
        #expect(last.map(\.title) == [String(localized: "Copy Name"), String(localized: "Copy Definition")])
        let expected: [Selector] = [
            #selector(DefinitionCopyCommandResponding.copyDefinitionNames(_:)),
            #selector(DefinitionCopyCommandResponding.copyDefinitionStatements(_:)),
        ]
        #expect(last.compactMap { $0.action } == expected)
        for action in expected {
            let name = NSStringFromSelector(action)
            #expect(DataGridViewController.instancesRespond(to: action), "\(name) reaches no grid")
            #expect(!MainSplitViewController.instancesRespond(to: action), "\(name) answered by the window")
        }
    }

    @Test("Edit > Copy Special holds a JSON or PHP tree's own copies, spelled as its row menu spells them")
    func copySpecialHoldsTheTreeCopies() throws {
        let edit = try #require(buildMenu().items.first { $0.title == EditMenuBuilder.title }?.submenu)
        let copySpecial = try #require(edit.items.first { $0.title == String(localized: "Copy Special") }?.submenu)
        let commands: [(title: String, action: Selector)] = [
            (TreeOutlineMenuCommand.copyKeyPath.title, #selector(TreeCopyCommandResponding.copyTreeKeyPaths(_:))),
            (TreeOutlineMenuCommand.copyKey.title, #selector(TreeCopyCommandResponding.copyTreeKeys(_:))),
            (TreeOutlineMenuCommand.copyLink.title, #selector(TreeCopyCommandResponding.copyTreeLink(_:))),
        ]
        for command in commands {
            let item = try #require(copySpecial.items.first { $0.action == command.action })
            #expect(item.title == command.title)
            #expect(item.target == nil)
            #expect(item.keyEquivalent.isEmpty)
            #expect(TreeOutlineView.instancesRespond(to: command.action))
            #expect(!DataGridViewController.instancesRespond(to: command.action))
            #expect(!MainSplitViewController.instancesRespond(to: command.action))
        }
    }

    @Test("Undo Delete and Go to Referenced Row in New Tab go to the focused grid")
    func gridRowCommandsHaveMenuItems() throws {
        let menu = buildMenu()
        let data = try #require(menu.items.first { $0.title == DataMenuBuilder.title }?.submenu)
        let navigate = try #require(menu.items.first { $0.title == NavigateMenuBuilder.title }?.submenu)
        let undoDelete = try #require(data.items.first { $0.title == String(localized: "Undo Delete") })
        let newTab = try #require(navigate.items.first {
            $0.title == String(localized: "Go to Referenced Row in New Tab")
        })

        #expect(undoDelete.action == #selector(DataGridViewController.undoDeleteFromMenu(_:)))
        #expect(newTab.action == #selector(DataGridViewController.openForeignKeyInNewTabFromMenu(_:)))
        for item in [undoDelete, newTab] {
            #expect(item.target == nil)
            #expect(item.keyEquivalent.isEmpty)
        }
    }

    @Test("View > Expand All and Collapse All go to the focused tree")
    func viewHoldsTheExpansionCommands() throws {
        let view = try #require(buildMenu().items.first { $0.title == ViewMenuBuilder.title }?.submenu)
        let commands: [(title: String, action: Selector)] = [
            (String(localized: "Expand All"), #selector(OutlineExpansionCommandResponding.expandAllRows(_:))),
            (String(localized: "Collapse All"), #selector(OutlineExpansionCommandResponding.collapseAllRows(_:))),
        ]
        for command in commands {
            let item = try #require(view.items.first { $0.title == command.title })
            #expect(item.action == command.action)
            #expect(item.target == nil)
            #expect(QueryPlanOutline.instancesRespond(to: command.action))
            #expect(TreeOutlineView.instancesRespond(to: command.action))
            #expect(!MainSplitViewController.instancesRespond(to: command.action))
        }
    }

    @Test("The Query menu carries Show Parameters and Explain With")
    func queryMenuCarriesTheBarCommands() throws {
        let bar = MainMenuBuilder.build(keyboard: KeyboardSettings()).bar
        let query = try #require(bar.items.first { $0.title == String(localized: "Query") }?.submenu)
        #expect(query.items.contains { $0.action == #selector(MainSplitViewController.toggleQueryParameters(_:)) })
        let explainWith = query.items.first { $0.identifier == QueryMenuBuilder.explainVariantsIdentifier }
        #expect(explainWith?.submenu?.delegate is ExplainVariantMenuDelegate)
        let explainIndex = try #require(query.items.firstIndex { $0.action == #selector(MainSplitViewController.explainQuery(_:)) })
        #expect(query.items[explainIndex + 1] === explainWith)
    }

    // #2172: a disabled Paste still owns Cmd+V and swallowed it window-wide; isEnabled's default: true would light it forever.
    @Test("Paste needs a connection and somewhere for the rows to land")
    func pasteNeedsSomewhereToLand() {
        var context = MenuValidationContext()
        context.canPasteRows = true
        #expect(!enabled(#selector(MainSplitViewController.paste(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.paste(_:)), context))
        context.canPasteRows = false
        #expect(!enabled(#selector(MainSplitViewController.paste(_:)), context))
    }

    // A view opens as a .table tab with isEditable false, so tab type alone would light Paste over read-only rows.
    @Test("Paste needs the tab to be editable, not merely a table tab")
    func pasteNeedsAnEditableTab() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.canPasteRows = false
        #expect(!enabled(#selector(MainSplitViewController.paste(_:)), context))
    }

    @Test("Paste is answered by its own arm, never by the default that enables everything else")
    func pasteIsNotAnsweredByTheDefaultArm() {
        let context = MenuValidationContext(hasSelectedWorkspace: true, isConnected: true)
        #expect(!enabled(#selector(MainSplitViewController.paste(_:)), context))
    }

    @Test("Save needs pending changes and a writable connection")
    func saveNeedsPendingChanges() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.hasPendingChanges = true
        #expect(enabled(#selector(MainSplitViewController.saveDocument(_:)), context))
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.saveDocument(_:)), context))
    }

    // Both handlers return at their first guard in states the old validation enabled, so the click did nothing.
    @Test("Save As needs a query tab, not just a connection")
    func saveAsNeedsAQueryTab() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
        context.isQueryTab = true
        #expect(enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
    }

    @Test("Export Results needs rows to export")
    func exportResultsNeedsRows() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.exportQueryResults(_:)), context))
        context.hasResultRows = true
        #expect(enabled(#selector(MainSplitViewController.exportQueryResults(_:)), context))
    }

    @Test("Export Results exports a Table Health tab's findings, and only while connected")
    func exportResultsOnTableHealth() {
        var context = MenuValidationContext()
        context.hasTableHealthFindings = true
        #expect(!enabled(#selector(MainSplitViewController.exportQueryResults(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.exportQueryResults(_:)), context))
    }

    @Test("Neither survives losing the connection")
    func bothStillNeedAConnection() {
        var context = MenuValidationContext()
        context.isQueryTab = true
        context.hasResultRows = true
        #expect(!enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.exportQueryResults(_:)), context))
    }

    @Test("Read-only connections block destructive commands")
    func readOnlyBlocksMutations() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.canInsertRows = true
        context.canDeleteRows = true
        context.isCurrentTabSchemaResolved = true
        context.hasTableSelection = true
        context.canTruncateSelectedTables = true
        context.canCreateTable = true
        context.canCreateView = true
        context.canCreateSchema = true
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.addRow(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.truncateTable(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.createNewTable(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.createNewView(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.createSchema(_:)), context))
    }

    @Test("New Table is disabled for an engine that cannot create a table")
    func newTableFollowsTheDriver() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.canCreateView = true
        #expect(!enabled(#selector(MainSplitViewController.createNewTable(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.createNewView(_:)), context))

        context.canCreateTable = true
        #expect(enabled(#selector(MainSplitViewController.createNewTable(_:)), context))
    }

    @Test("New View follows the driver's template")
    func newViewFollowsTheTemplate() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.createNewView(_:)), context))

        context.canCreateView = true
        #expect(enabled(#selector(MainSplitViewController.createNewView(_:)), context))

        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.createNewView(_:)), context))
    }

    @Test("New Schema needs an engine that creates schemas")
    func newSchemaNeedsTheCapability() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.createSchema(_:)), context))

        context.canCreateSchema = true
        #expect(enabled(#selector(MainSplitViewController.createSchema(_:)), context))

        context.isConnected = false
        #expect(!enabled(#selector(MainSplitViewController.createSchema(_:)), context))
    }

    @Test("New Folder needs the flat list on screen and ignores read-only")
    func newFolderNeedsTheFlatList() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.createTableFolder(_:)), context))

        context.canCreateTableFolder = true
        #expect(enabled(#selector(MainSplitViewController.createTableFolder(_:)), context))

        context.isReadOnly = true
        #expect(enabled(#selector(MainSplitViewController.createTableFolder(_:)), context))
    }

    // A view is a valid selection but can't be truncated; asking only for a selection offered Truncate and the server refused.
    @Test("Truncate Table is disabled for a selection holding nothing truncatable")
    func truncateNeedsATruncatableSelection() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.hasTableSelection = true
        context.canTruncateSelectedTables = false
        #expect(!enabled(#selector(MainSplitViewController.truncateTable(_:)), context))

        context.canTruncateSelectedTables = true
        #expect(enabled(#selector(MainSplitViewController.truncateTable(_:)), context))
    }

    @Test("Stop tracks execution, not connection")
    func cancelTracksExecution() {
        var context = MenuValidationContext()
        #expect(!enabled(#selector(MainSplitViewController.cancelQuery(_:)), context))
        context.isQueryExecuting = true
        context.isQueryStoppable = true
        #expect(enabled(#selector(MainSplitViewController.cancelQuery(_:)), context))
    }

    // A batch whose COMMIT is on the wire is executing yet unstoppable, so Cmd+. must dim.
    @Test("Stop dims while a batch is committing")
    func cancelDimsWhileCommitting() {
        var context = MenuValidationContext()
        context.isQueryExecuting = true
        context.isQueryStoppable = false
        #expect(!enabled(#selector(MainSplitViewController.cancelQuery(_:)), context))
    }

    @Test("Filter bar needs an active table result grid")
    func filterBarNeedsTableResultGrid() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.toggleFilterBar(_:)), context))
        context.canUseTableResultCommands = true
        #expect(enabled(#selector(MainSplitViewController.toggleFilterBar(_:)), context))
    }

    @Test("Highlight Rules needs a connected data grid with columns")
    func highlightRulesNeedsDataGrid() {
        var context = MenuValidationContext()
        context.canPresentHighlightRules = true
        #expect(!enabled(#selector(MainSplitViewController.showHighlightRules(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.showHighlightRules(_:)), context))
        context.canPresentHighlightRules = false
        #expect(!enabled(#selector(MainSplitViewController.showHighlightRules(_:)), context))
    }

    @Test("Wrap Text needs a connected data grid that offers it")
    func wrapTextNeedsDataGrid() {
        var context = MenuValidationContext()
        context.canToggleWrapText = true
        #expect(!enabled(#selector(MainSplitViewController.toggleWrapText(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.toggleWrapText(_:)), context))
        context.canToggleWrapText = false
        #expect(!enabled(#selector(MainSplitViewController.toggleWrapText(_:)), context))
    }

    @Test("Capability flags gate driver-specific commands")
    func capabilitiesGateCommands() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.showServerDashboard(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.showUsersAndRoles(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.openContainerSwitcher(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.showTableHealth(_:)), context))
        context.supportsServerDashboard = true
        context.supportsUserManagement = true
        context.supportsContainerSwitching = true
        context.supportsTableHealth = true
        context.hasDatabase = true
        #expect(enabled(#selector(MainSplitViewController.showServerDashboard(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.showUsersAndRoles(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.openContainerSwitcher(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.showTableHealth(_:)), context))
    }

    // A tab opened without one would check whatever database the sidebar browsed next.
    @Test("Table Health stays dim while the entry on screen names no database")
    func tableHealthNeedsADatabase() {
        var context = capableContext()
        context.isConnected = true
        context.hasDatabase = false
        #expect(!enabled(#selector(MainSplitViewController.showTableHealth(_:)), context))
        context.hasDatabase = true
        #expect(enabled(#selector(MainSplitViewController.showTableHealth(_:)), context))
    }

    // Everything else is switched on, so isConnected is the only thing left that can disable them.
    private func capableContext(phase: ConnectionWindowPhase, pane: ConnectionWindowPane) -> MenuValidationContext {
        var context = capableContext()
        context.isConnected = MainSplitViewController.isConnected(phase: phase, pane: pane)
        return context
    }

    private func capableContext() -> MenuValidationContext {
        var context = MenuValidationContext()
        context.canUseTableResultCommands = true
        context.canPresentHighlightRules = true
        context.canNavigatePages = true
        context.isQueryTab = true
        context.hasResultRows = true
        context.hasQueryText = true
        context.supportsExplain = true
        context.hasPendingChanges = true
        context.hasDataPendingChanges = true
        context.hasImportFormats = true
        context.supportsBackup = true
        context.supportsRestore = true
        context.supportsContainerSwitching = true
        context.supportsServerDashboard = true
        context.supportsUserManagement = true
        context.canInsertRows = true
        context.canDeleteRows = true
        context.supportsTableHealth = true
        context.hasDatabase = true
        context.isCurrentTabSchemaResolved = true
        context.hasTableSelection = true
        context.hasRowSelection = true
        context.canTruncateSelectedTables = true
        context.canDropSelectedTables = true
        context.canShowTableStructure = true
        context.canEditViewDefinition = true
        context.hasMaintenanceOperations = true
        context.canCreateTable = true
        context.canCreateView = true
        context.canCreateSchema = true
        context.canCreateTableFolder = true
        context.canInsertDocument = true
        context.canEditDocument = true
        return context
    }

    // A live coordinator is the case the old coordinator != nil check got wrong, so every phase gets a renderable session.
    private func livePane(for phase: ConnectionWindowPhase) -> ConnectionWindowPane {
        ConnectionWindowPaneResolver.pane(phase: phase, hasConnection: true, hasRenderableSession: true)
    }

    private var connectionScopedSelectors: [Selector] {
        [
            #selector(MainSplitViewController.refreshDatabase(_:)),
            #selector(MainSplitViewController.exportTables(_:)),
            #selector(MainSplitViewController.openQuickSwitcher(_:)),
            #selector(MainSplitViewController.goToNextPage(_:)),
            #selector(MainSplitViewController.saveDocument(_:)),
            #selector(MainSplitViewController.saveDocumentAs(_:)),
            #selector(MainSplitViewController.importData(_:)),
            #selector(MainSplitViewController.backupDatabase(_:)),
            #selector(MainSplitViewController.restoreDatabase(_:)),
            #selector(MainSplitViewController.executeQuery(_:)),
            #selector(MainSplitViewController.explainQuery(_:)),
            #selector(MainSplitViewController.previewSQL(_:)),
            #selector(MainSplitViewController.createNewTable(_:)),
            #selector(MainSplitViewController.createNewView(_:)),
            #selector(MainSplitViewController.createSchema(_:)),
            #selector(MainSplitViewController.createTableFolder(_:)),
            #selector(MainSplitViewController.openContainerSwitcher(_:)),
            #selector(MainSplitViewController.showServerDashboard(_:)),
            #selector(MainSplitViewController.showUsersAndRoles(_:)),
            #selector(MainSplitViewController.showTableHealth(_:)),
            #selector(MainSplitViewController.toggleFilterBar(_:)),
            #selector(MainSplitViewController.showHighlightRules(_:))
        ]
    }

    // These gate on state the coordinator keeps across a lost session, so each needs the connection or stays lit.
    private var contentScopedSelectors: [Selector] {
        [
            #selector(MainSplitViewController.addRow(_:)),
            #selector(MainSplitViewController.duplicateRow(_:)),
            #selector(MainSplitViewController.editDocument(_:)),
            #selector(MainSplitViewController.insertDocument(_:)),
            #selector(MainSplitViewController.truncateTable(_:)),
            #selector(MainSplitViewController.delete(_:)),
            #selector(MainSplitViewController.showTableStructure(_:)),
            #selector(MainSplitViewController.editViewDefinition(_:)),
            #selector(MainSplitViewController.runMaintenanceOperation(_:))
        ]
    }

    // Both pre-fill from the schema's server-filled columns, so they wait for it rather than stage NULL into an identity column.
    @Test("Add Row and Duplicate Row wait for the schema to resolve")
    func rowInsertionWaitsForTheSchema() {
        var context = capableContext()
        context.isConnected = true
        context.isCurrentTabSchemaResolved = false
        #expect(!enabled(#selector(MainSplitViewController.addRow(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.duplicateRow(_:)), context))
        context.isCurrentTabSchemaResolved = true
        #expect(enabled(#selector(MainSplitViewController.addRow(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.duplicateRow(_:)), context))
    }

    @Test("Insert Document stays dimmed on an engine without whole-document writes")
    func insertDocumentNeedsADocumentEngine() {
        var context = capableContext()
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.insertDocument(_:)), context))
        context.canInsertDocument = false
        #expect(!enabled(#selector(MainSplitViewController.insertDocument(_:)), context))
    }

    @Test("A read-only connection dims Insert Document")
    func insertDocumentRespectsReadOnly() {
        var context = capableContext()
        context.isConnected = true
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.insertDocument(_:)), context))
    }

    @Test("Edit Document needs one row whose document the driver can find, and stays dimmed on a read-only connection")
    func editDocumentGate() {
        var context = capableContext()
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.editDocument(_:)), context))
        context.canEditDocument = false
        #expect(!enabled(#selector(MainSplitViewController.editDocument(_:)), context))
        context.canEditDocument = true
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.editDocument(_:)), context))
    }

    @Test("A stale selection does not keep content commands enabled without a connection")
    func contentCommandsNeedTheConnection() {
        var context = capableContext()
        context.isConnected = false
        for selector in contentScopedSelectors {
            #expect(!enabled(selector, context), "\(selector) stayed enabled without a connection")
        }
        context.isConnected = true
        for selector in contentScopedSelectors {
            #expect(enabled(selector, context), "\(selector) stayed disabled while connected")
        }
    }

    @Test("Only a connected phase enables connection-scoped commands")
    func onlyConnectedPhaseEnablesCommands() {
        let disabled: [ConnectionWindowPhase] = [
            .idle,
            .connecting,
            .unavailable(.notConnected),
            .unavailable(.cancelled),
            .unavailable(.disconnected(nil)),
            .unavailable(.disconnectedByUser),
            .unavailable(.failed(ConnectionFailureInfo(message: "connection refused"))),
            .unavailable(.actionRequired(ConnectionFailureInfo(message: "plugin missing"), .installPlugin)),
            .closing
        ]
        let gated = connectionScopedSelectors + contentScopedSelectors
        for phase in disabled {
            let context = capableContext(phase: phase, pane: livePane(for: phase))
            for selector in gated {
                #expect(!enabled(selector, context), "\(selector) stayed enabled in phase \(phase)")
            }
        }

        let connected = capableContext(phase: .connected, pane: livePane(for: .connected))
        for selector in gated {
            #expect(enabled(selector, connected), "\(selector) stayed disabled while connected")
        }
    }

    @Test("A connected phase with nothing renderable enables nothing")
    func connectedWithoutRenderableSessionStaysDisabled() {
        let pane = ConnectionWindowPaneResolver.pane(
            phase: .connected,
            hasConnection: true,
            hasRenderableSession: false
        )
        let context = capableContext(phase: .connected, pane: pane)
        #expect(!context.isConnected)
        #expect(!enabled(#selector(MainSplitViewController.executeQuery(_:)), context))
    }

    @Test("Connection state comes from the phase, not from a surviving object graph")
    func connectionStateFollowsPhase() {
        #expect(MainSplitViewController.isConnected(phase: .connected, pane: .content))
        #expect(!MainSplitViewController.isConnected(phase: .connecting, pane: .connecting))
        #expect(!MainSplitViewController.isConnected(phase: .idle, pane: .content))
        #expect(!MainSplitViewController.isConnected(phase: .closing, pane: .empty))
        #expect(!MainSplitViewController.isConnected(
            phase: .unavailable(.disconnectedByUser),
            pane: .unavailable(.disconnectedByUser)
        ))
    }

    @Test("Find needs an editor or a mounted data grid, not merely a result that can be filtered")
    func findNeedsAnEditor() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.performFind(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.findNext(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.findPrevious(_:)), context))
        context.canUseTableResultCommands = true
        #expect(!enabled(#selector(MainSplitViewController.performFind(_:)), context))
        context.canUseGridFindCommands = true
        #expect(enabled(#selector(MainSplitViewController.performFind(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.findNext(_:)), context))
        context.canUseTableResultCommands = false
        context.canUseGridFindCommands = false
        context.hasEditorForFind = true
        #expect(enabled(#selector(MainSplitViewController.performFind(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.findNext(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.findPrevious(_:)), context))
    }

    // The grid's find bar has a replacement field and reads a selected cell as its term, so both follow Find.
    @Test("Find and Replace and Use Selection for Find fall back to a mounted data grid")
    func replaceAndUseSelectionReachTheGrid() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.performFindAndReplace(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.useSelectionForFind(_:)), context))
        context.canUseGridFindCommands = true
        #expect(enabled(#selector(MainSplitViewController.performFindAndReplace(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.useSelectionForFind(_:)), context))
        context.hasDataGridRowSelection = true
        #expect(enabled(#selector(MainSplitViewController.useSelectionForFind(_:)), context))
    }

    @Test("An unknown selector stays enabled so the chain can answer for it")
    func unknownSelectorsFallThrough() {
        #expect(enabled(#selector(NSWindow.performClose(_:)), MenuValidationContext()))
    }

    @Test("Object commands need exactly one selected object")
    func objectCommandsNeedSingleSelection() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.showTableStructure(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.editViewDefinition(_:)), context))
        context.canShowTableStructure = true
        #expect(enabled(#selector(MainSplitViewController.showTableStructure(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.editViewDefinition(_:)), context))
        context.canEditViewDefinition = true
        #expect(enabled(#selector(MainSplitViewController.editViewDefinition(_:)), context))
    }

    // The sidebar hides it on a read-only connection; the menu bar left it on and the save then failed at the gate.
    @Test("Editing a view definition is disabled on a read-only connection")
    func editViewDefinitionNeedsWriteAccess() {
        var context = MenuValidationContext()
        context.isConnected = true
        context.canEditViewDefinition = true
        #expect(enabled(#selector(MainSplitViewController.editViewDefinition(_:)), context))
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.editViewDefinition(_:)), context))
    }

    // Reading a definition writes nothing, so these stay available read-only, as the sidebar offers them.
    @Test("Show DDL and Copy DDL need a view and survive read-only")
    func ddlCommandsFollowTheSelectedObject() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.showObjectDDL(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.copyObjectDDL(_:)), context))
        context.canShowObjectDDL = true
        #expect(enabled(#selector(MainSplitViewController.showObjectDDL(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.copyObjectDDL(_:)), context))
        context.isReadOnly = true
        #expect(enabled(#selector(MainSplitViewController.showObjectDDL(_:)), context))
    }

    @Test("Save As and Open in New Tab reach code a tab shows, with no connection needed")
    func shownCodeCommands() {
        var context = MenuValidationContext()
        #expect(!enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.openShownCodeInNewQueryTab(_:)), context))
        context.hasShownCode = true
        #expect(enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.openShownCodeInNewQueryTab(_:)), context))
        context.hasShownCode = false
        context.isConnected = true
        context.isQueryTab = true
        #expect(enabled(#selector(MainSplitViewController.saveDocumentAs(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.openShownCodeInNewQueryTab(_:)), context))
    }

    @Test("Refresh and Edit Comment need the driver and the object to support them")
    func refreshAndCommentNeedSupport() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.refreshMaterializedView(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.editObjectComment(_:)), context))
        context.canRefreshMaterializedView = true
        context.canEditObjectComment = true
        #expect(enabled(#selector(MainSplitViewController.refreshMaterializedView(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.editObjectComment(_:)), context))
    }

    @Test("Run Routine needs a routine the driver can call, and stays on for a read-only connection")
    func runRoutineNeedsARoutine() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.runRoutine(_:)), context))
        context.canRunRoutine = true
        #expect(enabled(#selector(MainSplitViewController.runRoutine(_:)), context))
        context.isReadOnly = true
        #expect(enabled(#selector(MainSplitViewController.runRoutine(_:)), context))
        context.isPresentingSheet = true
        #expect(!enabled(#selector(MainSplitViewController.runRoutine(_:)), context))
    }

    @Test("The sequence commands need the driver and a selected sequence, and New Sequence a template")
    func sequenceCommandsNeedSupport() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.setSequenceNextValue(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.editSequence(_:)), context))
        #expect(!enabled(#selector(MainSplitViewController.createNewSequence(_:)), context))
        context.canSetSequenceNextValue = true
        context.canEditSequence = true
        context.canCreateSequence = true
        #expect(enabled(#selector(MainSplitViewController.setSequenceNextValue(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.editSequence(_:)), context))
        #expect(enabled(#selector(MainSplitViewController.createNewSequence(_:)), context))
        context.isReadOnly = true
        #expect(!enabled(#selector(MainSplitViewController.createNewSequence(_:)), context))
        context.isConnected = false
        #expect(!enabled(#selector(MainSplitViewController.setSequenceNextValue(_:)), context))
    }

    @Test("Maintenance stays disabled when the driver offers no operations")
    func maintenanceNeedsOperations() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.runMaintenanceOperation(_:)), context))
        context.hasMaintenanceOperations = true
        #expect(enabled(#selector(MainSplitViewController.runMaintenanceOperation(_:)), context))
    }

    // Sidebar commands mirrored for the keyboard; they validate on the same facts as the sidebar's own menu.
    @Test("Copying is offered only on an engine that can copy")
    func copyObjectsNeedsASQLEngine() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.copyObjectsToDatabase(_:)), context))
        context.canCopyObjects = true
        #expect(enabled(#selector(MainSplitViewController.copyObjectsToDatabase(_:)), context))
    }

    @Test("Duplicate Database needs a driver that creates databases")
    func duplicateDatabaseNeedsContainers() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.duplicateCurrentDatabase(_:)), context))
        context.canDuplicateDatabase = true
        #expect(enabled(#selector(MainSplitViewController.duplicateCurrentDatabase(_:)), context))
    }

    @Test("Build Join Query needs a connection and an engine that can join on foreign keys")
    func buildJoinQueryNeedsAnEligibleEngine() {
        var context = MenuValidationContext()
        context.canBuildJoinQuery = true
        #expect(!enabled(#selector(MainSplitViewController.buildJoinQuery(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.buildJoinQuery(_:)), context))
        context.canBuildJoinQuery = false
        #expect(!enabled(#selector(MainSplitViewController.buildJoinQuery(_:)), context))
    }

    @Test("Search Database needs a connection and an engine it can search")
    func searchDatabaseNeedsAnEligibleEngine() {
        var context = MenuValidationContext()
        context.canSearchDatabase = true
        #expect(!enabled(#selector(MainSplitViewController.searchDatabase(_:)), context))
        context.isConnected = true
        #expect(enabled(#selector(MainSplitViewController.searchDatabase(_:)), context))
        context.canSearchDatabase = false
        #expect(!enabled(#selector(MainSplitViewController.searchDatabase(_:)), context))
    }

    @Test("New Database needs a driver that switches containers")
    func createDatabaseNeedsContainerSupport() {
        var context = MenuValidationContext()
        context.isConnected = true
        #expect(!enabled(#selector(MainSplitViewController.createNewDatabase(_:)), context))
        context.canCreateDatabase = true
        #expect(enabled(#selector(MainSplitViewController.createNewDatabase(_:)), context))
    }
}

@MainActor
struct DatabaseMenuCommandTests {
    private func databaseMenu() -> NSMenu? {
        buildMenu().items.first { $0.title == String(localized: "Database") }?.submenu
    }

    private func databaseItems() -> [NSMenuItem] {
        databaseMenu().map(flatten) ?? []
    }

    private func submenu(_ title: String) -> NSMenu? {
        databaseMenu()?.items.first { $0.title == title }?.submenu
    }

    @Test("Object holds one Copy To beside Duplicate Database, and no Transfer To anywhere in Database")
    func oneCopyToInObject() {
        let object = submenu(String(localized: "Object"))?.items.map(\.title) ?? []
        let copy = String(localized: "Copy To\u{2026}")

        #expect(object.filter { $0 == copy }.count == 1)
        #expect(object.contains(String(localized: "Duplicate Database\u{2026}")))
        #expect(!databaseItems().contains { $0.title.hasPrefix("Transfer") })
        #expect(databaseItems().filter { $0.title == copy }.count == 1)
    }

    @Test("Every command deferred from the first pass is present")
    func deferredCommandsArePresent() {
        let titles = databaseItems().map(\.title)
        for expected in [
            String(localized: "New Database…"),
            String(localized: "Show Table Structure"),
            String(localized: "Edit View Definition…"),
            String(localized: "Table Maintenance"),
            String(localized: "Favorite Database"),
            String(localized: "Disconnect"),
            String(localized: "Reconnect")
        ] {
            #expect(titles.contains(expected), "Database menu is missing \(expected)")
        }
    }

    @Test("Table Maintenance fills itself when the submenu opens")
    func maintenanceSubmenuIsDelegateDriven() {
        let container = databaseItems().first { $0.title == String(localized: "Table Maintenance") }
        let submenu = container?.submenu
        #expect(submenu?.delegate != nil, "Driver-specific operations must be built on menuNeedsUpdate")
        #expect(submenu?.items.isEmpty == true, "The submenu is filled when it opens, not at build time")
    }

    // The keyboard path to favorites: the row star is hover-only and the context menus need a right-click.
    @Test("Favorite Database fills itself when the submenu opens")
    func favoriteDatabaseSubmenuIsDelegateDriven() {
        let container = databaseMenu()?.items.first { $0.title == String(localized: "Favorite Database") }
        let submenu = container?.submenu
        #expect(submenu?.delegate != nil, "The current environment must be read on menuNeedsUpdate")
        #expect(submenu?.items.isEmpty == true, "The submenu is filled when it opens, not at build time")
    }

    @Test("Database > New ends with New Folder after New Sequence, routed through the responder chain")
    func newFolderFollowsNewSequence() throws {
        let items = submenu(String(localized: "New"))?.items ?? []
        let sequenceIndex = try #require(items.firstIndex { $0.title == String(localized: "New Sequence…") })
        try #require(sequenceIndex + 1 < items.count)
        let folder = items[sequenceIndex + 1]

        #expect(folder.title == String(localized: "New Folder"))
        #expect(folder.action == #selector(MainSplitViewController.createTableFolder(_:)))
        #expect(folder.target == nil)
    }

    @Test("Disconnect and Reconnect route through the responder chain")
    func connectionCommandsUseTheResponderChain() {
        let items = (databaseMenu()?.items ?? []).filter {
            $0.title == String(localized: "Disconnect") || $0.title == String(localized: "Reconnect")
        }
        #expect(items.count == 2)
        for item in items {
            #expect(item.target == nil)
        }
        #expect(items.first { $0.title == String(localized: "Disconnect") }?.action
            == #selector(MainSplitViewController.requestDisconnect))
        #expect(items.first { $0.title == String(localized: "Reconnect") }?.action
            == #selector(MainSplitViewController.retryConnection))
    }

    @Test("Edit Connection… opens the form from the connection window, through the responder chain, before Disconnect")
    func editConnectionSitsBeforeDisconnect() throws {
        let items = databaseMenu()?.items ?? []
        let edit = try #require(items.firstIndex { $0.title == String(localized: "Edit Connection…") })
        let disconnect = try #require(items.firstIndex { $0.title == String(localized: "Disconnect") })

        #expect(edit < disconnect)
        #expect(items[edit].action == #selector(MainSplitViewController.editConnection(_:)))
        #expect(items[edit].target == nil)
    }

    @Test("Database > Switch Database… is the command Command-K runs")
    func switchDatabaseNamesCommandK() {
        #expect(databaseItems().contains { $0.title == String(localized: "Switch Database…") })
        #expect(!databaseItems().contains { $0.title == "Open Database…" })
    }
}

@MainActor
struct DataSetValueMenuTests {
    @Test("Set Value names NULL in words a beginner reads, with the database term beside it")
    func nullReadsAsNoValue() {
        #expect(SetValueOptions.title(for: .null) == "No Value (NULL)")
    }

    private struct Leaf {
        let title: String
        let action: Selector
        let shortcut: ShortcutAction
    }

    private static let leaves: [Leaf] = [
        Leaf(
            title: SetValueOptions.title(for: .empty),
            action: #selector(SetValueCommandResponding.setValueEmpty(_:)),
            shortcut: .setValueEmpty
        ),
        Leaf(
            title: SetValueOptions.title(for: .null),
            action: #selector(SetValueCommandResponding.setValueNull(_:)),
            shortcut: .setValueNull
        ),
        Leaf(
            title: SetValueOptions.title(for: .defaultValue),
            action: #selector(SetValueCommandResponding.setValueDefault(_:)),
            shortcut: .setValueDefault
        ),
        Leaf(
            title: SetValueOptions.title(for: .uuid(.v4)),
            action: #selector(SetValueCommandResponding.generateUUIDv4(_:)),
            shortcut: .generateUUIDv4
        ),
        Leaf(
            title: SetValueOptions.title(for: .uuid(.v7)),
            action: #selector(SetValueCommandResponding.generateUUIDv7(_:)),
            shortcut: .generateUUIDv7
        ),
        Leaf(
            title: String(localized: "Set Cells to Value…"),
            action: #selector(SetValueCommandResponding.setCellsToValue(_:)),
            shortcut: .setCellsToValue
        ),
    ]

    private func dataMenu() throws -> NSMenu {
        try #require(DataMenuBuilder.build(keyboard: KeyboardSettings()).submenu)
    }

    private func setValueItem(in data: NSMenu) throws -> NSMenuItem {
        try #require(data.items.first { $0.title == String(localized: "Set Value") })
    }

    // The row commands come first, Add, Duplicate, Delete and its undo, then the value commands.
    @Test("Set Value sits between Undo Delete and Edit Value, outside the data file section")
    func placement() throws {
        let data = try dataMenu()
        let titles = data.items.map(\.title)
        let duplicate = try #require(titles.firstIndex(of: String(localized: "Duplicate Row")))
        let delete = try #require(titles.firstIndex(of: String(localized: "Delete Rows")))
        let undoDelete = try #require(titles.firstIndex(of: String(localized: "Undo Delete")))
        let setValue = try #require(titles.firstIndex(of: String(localized: "Set Value")))
        let editValue = try #require(titles.firstIndex(of: String(localized: "Edit Value")))
        #expect(duplicate + 1 == delete)
        #expect(delete + 1 == undoDelete)
        #expect(undoDelete + 1 == setValue)
        #expect(setValue + 1 == editValue)

        let item = data.items[setValue]
        #expect(item.submenu != nil)
        #expect(!DataFileMenuGroup.items(in: data).contains { $0 === item })
    }

    @Test("Set Value says what the grid's context menu says, in its order")
    func leavesMatchTheContextMenu() throws {
        let setValue = try setValueItem(in: dataMenu())
        let items = try #require(setValue.submenu).items
        let separators = items.map { $0.isSeparatorItem }
        #expect(separators == [false, false, false, true, false, false, true, false])

        let commands = items.filter { !$0.isSeparatorItem }
        let titles = commands.map { $0.title }
        let actions = commands.map { $0.action }
        let identifiers = commands.map { $0.identifier }
        let expectedTitles = Self.leaves.map { $0.title }
        let expectedActions: [Selector?] = Self.leaves.map { $0.action }
        let expectedIdentifiers: [NSUserInterfaceItemIdentifier?] = Self.leaves.map {
            MenuItemFactory.identifier(for: $0.shortcut)
        }
        #expect(titles == expectedTitles)
        #expect(actions == expectedActions)
        #expect(identifiers == expectedIdentifiers)
        // Set Value to NULL ships with a key (#4944); the others ship unbound.
        for (item, leaf) in zip(commands, Self.leaves) {
            #expect(item.target == nil, "\(item.title) bypasses the responder chain")
            #expect(
                item.keyEquivalent.isEmpty == (KeyboardSettings.default.shortcut(for: leaf.shortcut) == nil),
                "\(item.title) has the key its default shortcut gives it"
            )
        }
    }

    @Test("Only the data grid answers Set Value, so the items dim wherever else focus is")
    func onlyTheGridAnswers() {
        for leaf in Self.leaves {
            let name = NSStringFromSelector(leaf.action)
            let gridAnswers = DataGridTableView.instancesRespond(to: leaf.action)
                || DataGridViewController.instancesRespond(to: leaf.action)
            #expect(gridAnswers, "\(name) reaches no grid")
            #expect(!MainSplitViewController.instancesRespond(to: leaf.action), "\(name) answered by the window")
            #expect(!DataFileSplitViewController.instancesRespond(to: leaf.action), "\(name) answered by the window")
        }
    }

    @Test("Showing or hiding the data file section leaves Set Value in place")
    func dataGroupLeavesSetValueVisible() throws {
        let data = try dataMenu()
        let setValue = try setValueItem(in: data)
        let children = setValue.submenu?.items ?? []
        #expect(children.count == 8)
        for shown in [true, false] {
            DataFileMenuGroup.setShown(shown, in: data)
            #expect(!setValue.isHidden, "data group shown: \(shown)")
            #expect(children.allSatisfy { !$0.isHidden }, "data group shown: \(shown)")
        }
    }

    @Test("Each Set Value command is a Data Grid row in Settings, and only Set Value to NULL has a default key")
    func shortcutRowsShipUnbound() {
        for leaf in Self.leaves {
            let action = leaf.shortcut
            #expect(action.category == .dataGrid, "\(action.rawValue)")
            #expect(action.context == .dataGrid, "\(action.rawValue)")
            #expect(!action.displayName.isEmpty, "\(action.rawValue)")
            guard action != .setValueNull else { continue }
            #expect(KeyboardSettings.defaultShortcuts[action] == nil, "\(action.rawValue)")
            #expect(KeyboardSettings.default.shortcut(for: action) == nil, "\(action.rawValue)")
        }
        #expect(KeyboardSettings.default.shortcut(for: .setValueNull) != nil)
        #expect(ShortcutAction.generateUUIDv4.displayName == SetValueOptions.title(for: .uuid(.v4)))
        #expect(ShortcutAction.generateUUIDv7.displayName == SetValueOptions.title(for: .uuid(.v7)))
        #expect(ShortcutAction.setCellsToValue.displayName == String(localized: "Set Cells to Value…"))
    }

    @Test("A key the user gives a Set Value command reaches its menu item")
    func reboundSetValueCommandApplies() {
        let menu = buildMenu()
        var keyboard = KeyboardSettings()
        keyboard.setShortcut(.character("u", command: true, option: true, control: true), for: .generateUUIDv4)
        MainMenuKeyEquivalentSync.apply(keyboard: keyboard, to: menu)

        let item = flatten(menu).first { $0.identifier == MenuItemFactory.identifier(for: .generateUUIDv4) }
        #expect(item?.title == SetValueOptions.title(for: .uuid(.v4)))
        #expect(item?.keyEquivalent == "u")
        #expect(item?.keyEquivalentModifierMask == [.command, .option, .control])
    }
}
