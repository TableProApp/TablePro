//
//  CommandRegistryTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import Testing

private func flatten(_ menu: NSMenu) -> [NSMenuItem] {
    menu.items.flatMap { item -> [NSMenuItem] in
        guard let submenu = item.submenu else { return [item] }
        return [item] + flatten(submenu)
    }
}

@MainActor
struct CommandRegistryTests {
    private let layout = KeyboardLayout.current

    @Test("Every command id is unique across rebindable and fixed commands")
    func idsAreUnique() {
        let ids = CommandRegistry.ids
        let duplicates = Dictionary(grouping: ids, by: { $0 }).filter { $0.value.count > 1 }.keys
        #expect(duplicates.isEmpty, "\(duplicates)")
        #expect(CommandRegistry.commands.count == ShortcutAction.allCases.count)
    }

    // Settings stores overrides by rawValue, so an id that drifted from it would drop every saved binding for that command.
    @Test("A command's id is its ShortcutAction raw value")
    func idsAreRawValues() {
        for command in CommandRegistry.commands {
            #expect(command.id == command.action.rawValue)
            #expect(ShortcutAction(rawValue: command.id) == command.action)
        }
    }

    @Test("No two defaults share a key in contexts that can be active at once")
    func defaultsDoNotConflictWithinAContext() {
        let bound = CommandRegistry.commands.compactMap { command in
            command.defaultKey.map { (command: command, key: $0.resolved(on: layout)) }
        }
        for outer in bound.indices {
            for inner in bound.indices where inner > outer {
                let (a, b) = (bound[outer], bound[inner])
                guard a.key == b.key, a.command.context.overlaps(b.command.context) else { continue }
                Issue.record("\(a.command.id) and \(b.command.id) share \(a.key.displayString)")
            }
        }
    }

    @Test("No rebindable default takes a key a fixed command or a view owns")
    func defaultsAvoidOwnedKeys() {
        let owned = CommandRegistry.ownedKeys.map { $0.key.resolved(on: layout) }
        let owners = Dictionary(grouping: owned, by: { $0 })
        #expect(owners.allSatisfy { $0.value.count == 1 }, "Two fixed commands share a key")
        for command in CommandRegistry.commands {
            guard let key = command.defaultKey?.resolved(on: layout) else { continue }
            #expect(owners[key] == nil, "\(command.id) defaults to the owned key \(key.displayString)")
        }
    }

    @Test("Control-Command-1 to 4 belong to the four sidebar navigators and nothing else")
    func navigatorKeysBelongToTheNavigators() {
        let navigatorActions: [ShortcutAction] = [
            .showObjectsNavigator, .showQueriesNavigator, .showHistoryNavigator, .showSearchNavigator,
        ]
        let navigators = CommandRegistry.navigatorKeys.map { $0.resolved(on: layout) }
        #expect(Set(navigators).count == 4)
        #expect(navigatorActions.map { CommandRegistry.command(for: $0).defaultKey?.resolved(on: layout) } == navigators)
        let others = CommandRegistry.commands.filter { !navigatorActions.contains($0.action) }
        let taken = others.compactMap { $0.defaultKey?.resolved(on: layout) }
            + CommandRegistry.ownedKeys.map { $0.key.resolved(on: layout) }
        #expect(Set(navigators).isDisjoint(with: taken))

        let menu = MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: Set(AppModule.allCases)).bar
        let digits = flatten(menu).filter {
            $0.keyEquivalentModifierMask == [.command, .control] && ["1", "2", "3", "4"].contains($0.keyEquivalent)
        }
        #expect(digits.map { $0.title } == SidebarNavigator.allCases.map { $0.title })
    }

    // Raw values from before the registry, several of them for commands this change renamed.
    @Test("An override stored under a pre-registry raw value still reaches its menu item", arguments: [
        "executeQuery", "cancelQuery", "export", "quickSwitcher", "saveChanges", "toggleTableBrowser", "newTab", "refresh",
    ])
    func storedOverrideStillApplies(rawValue: String) throws {
        let action = try #require(ShortcutAction(rawValue: rawValue))
        let key = BoundKey.character("k", command: true, option: true, control: true)
        let stored = try JSONEncoder().encode(KeyboardSettings(shortcuts: [rawValue: key]))
        let keyboard = try JSONDecoder().decode(KeyboardSettings.self, from: stored)

        let menu = MainMenuBuilder.build(keyboard: keyboard, modules: []).bar
        let item = try #require(flatten(menu).first { $0.identifier == MenuItemFactory.identifier(for: action) })
        #expect(item.keyEquivalent == "k")
        #expect(item.keyEquivalentModifierMask == [.command, .option, .control])
    }

    // D-14: one name per command. Close is retitled from the front window before it shows, so it is built with that title.
    @Test("Every menu item a command builds carries the registry's title")
    func menuTitlesComeFromTheRegistry() {
        let items = flatten(MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: Set(AppModule.allCases)).bar)
        for action in ShortcutAction.allCases where action != .closeTab {
            let item = items.first { $0.identifier == MenuItemFactory.identifier(for: action) }
            #expect(item?.title == action.menuTitle, "\(action.rawValue)")
        }
        for command in FixedCommand.allCases {
            let item = items.first { $0.identifier == MenuItemFactory.identifier(for: command) }
            #expect(item?.title == command.title, "\(command.id)")
        }
    }
}

@MainActor
struct MenuBarLayoutTests {
    private func bar(modules: Set<AppModule> = Set(AppModule.allCases)) -> NSMenu {
        MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: modules).bar
    }

    private func menu(_ title: String, in bar: NSMenu) -> NSMenu? {
        bar.items.first { $0.title == title }?.submenu
    }

    @Test("Ten menus with every module off, and Debug before Window while its module is on")
    func tenMenusInOrder() {
        let ten = [
            "TablePro", String(localized: "File"), EditMenuBuilder.title, ViewMenuBuilder.title, NavigateMenuBuilder.title,
            String(localized: "Query"), DataMenuBuilder.title, String(localized: "Database"), String(localized: "Window"),
            String(localized: "Help"),
        ]
        #expect(bar(modules: []).items.map { $0.title } == ten)

        var withDebug = ten
        withDebug.insert(DebugMenuBuilder.title, at: 8)
        #expect(bar().items.map { $0.title } == withDebug)
    }

    @Test("Every rebindable and fixed command is placed exactly once")
    func everyCommandIsPlacedOnce() {
        let identifiers = flatten(bar()).compactMap { $0.identifier }
        for action in ShortcutAction.allCases {
            let count = identifiers.filter { $0 == MenuItemFactory.identifier(for: action) }.count
            #expect(count == 1, "\(action.rawValue) is on \(count) items")
        }
        for command in FixedCommand.allCases {
            let count = identifiers.filter { $0 == MenuItemFactory.identifier(for: command) }.count
            #expect(count == 1, "\(command.id) is on \(count) items")
        }
    }

    // ia.md section 4: what each moved command's new menu is.
    @Test("Moved commands land in the menu the information architecture names", arguments: [
        (ShortcutAction.addRow, "Data"), (.duplicateRow, "Data"), (.setValueNull, "Data"), (.restorePreviousValues, "Data"),
        (.openValueEditor, "Data"), (.refresh, "Data"), (.firstPage, "Data"), (.lastPage, "Data"),
        (.quickSwitcher, "Navigate"), (.navigateBack, "Navigate"), (.showNextTab, "Navigate"),
        (.switchToRecentTab, "Navigate"), (.showNextWorkspace, "Navigate"), (.focusEditor, "Navigate"),
        (.jumpToColumn, "Navigate"), (.previewFKReference, "Navigate"), (.closeResultTab, "Query"),
        (.showServerDashboard, "Database"), (.commitTransaction, "Database"), (.truncateTable, "Database"), (.disconnect, "Database"),
    ])
    func movedCommandsLand(action: ShortcutAction, menuKey: String) throws {
        let titles = [
            "Data": DataMenuBuilder.title, "Navigate": NavigateMenuBuilder.title,
            "Query": String(localized: "Query"), "Database": String(localized: "Database"),
        ]
        let title = try #require(titles[menuKey])
        let target = try #require(menu(title, in: bar()))
        #expect(flatten(target).contains { $0.identifier == MenuItemFactory.identifier(for: action) })
    }

    @Test("Edit keeps editing: no row, page or refresh command is left in it")
    func editHoldsOnlyEditing() throws {
        let edit = try #require(menu(EditMenuBuilder.title, in: bar()))
        let ids = Set(flatten(edit).compactMap { $0.identifier })
        for action in [ShortcutAction.addRow, .duplicateRow, .setValueEmpty, .restorePreviousValues, .jumpToColumn] {
            #expect(!ids.contains(MenuItemFactory.identifier(for: action)), "\(action.rawValue)")
        }
    }

    @Test("Command-1 to 8 select tabs 1 to 8 and Command-9 selects the last tab, all in Navigate")
    func numberedTabKeys() throws {
        let navigate = try #require(menu(NavigateMenuBuilder.title, in: bar()))
        let numbered = navigate.items.filter { $0.action == #selector(MainSplitViewController.selectNumberedTab(_:)) }
        #expect(numbered.map { $0.keyEquivalent } == (1...8).map(String.init))
        #expect(numbered.map { $0.tag } == Array(1...8))
        #expect(numbered.allSatisfy { $0.keyEquivalentModifierMask == .command })

        let last = try #require(navigate.items.first { $0.action == #selector(MainSplitViewController.selectLastEditorTab(_:)) })
        #expect(last.title == String(localized: "Select Last Tab"))
        #expect(last.keyEquivalent == "9")
        #expect(last.keyEquivalentModifierMask == .command)
        #expect(MainSplitViewController.instancesRespond(to: #selector(MainSplitViewController.selectLastEditorTab(_:))))
    }
}
