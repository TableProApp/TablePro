import AppKit
import Foundation
@testable import TablePro
import Testing
import UserNotifications

// An off module leaves nothing behind (apple/AGENTS.md, Where a feature belongs): no terminal command in the menu bar, no Keyboard row,
// no registry entry and no subscription.
@MainActor
struct TerminalModuleResidueTests {
    private static let actions: Set<Selector> = [
        #selector(MainSplitViewController.newTerminalTab(_:)),
        #selector(MainSplitViewController.openTerminalClient(_:)),
        #selector(MainSplitViewController.openSSHShell(_:)),
        #selector(MainSplitViewController.runFileInTerminalClient(_:)),
        #selector(MainSplitViewController.clearTerminal(_:)),
        #selector(MainSplitViewController.selectTerminalCommandOutput(_:)),
        #selector(MainSplitViewController.jumpToPreviousTerminalPrompt(_:)),
        #selector(MainSplitViewController.jumpToNextTerminalPrompt(_:)),
    ]

    private func terminalItems(in menu: NSMenu) -> [NSMenuItem] {
        menu.items.flatMap { item -> [NSMenuItem] in
            let own = item.action.map { Self.actions.contains($0) } == true ? [item] : []
            return own + (item.submenu.map(terminalItems(in:)) ?? [])
        }
    }

    @Test("Off: the menu bar has no terminal command and no key equivalent")
    func offLeavesNoMenuItem() {
        let bar = MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: []).bar
        #expect(terminalItems(in: bar).isEmpty)
    }

    @Test("On: every terminal command exists, Run File after the run commands, and off removes them")
    func togglesWithModule() throws {
        let built = MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: [.terminal])
        let items = terminalItems(in: built.bar)
        #expect(items.count == 8)
        let newTab = items.first { $0.action == #selector(MainSplitViewController.newTerminalTab(_:)) }
        #expect(newTab?.keyEquivalent == "t")
        #expect(newTab?.keyEquivalentModifierMask == [.command, .control])
        let clear = items.first { $0.action == #selector(MainSplitViewController.clearTerminal(_:)) }
        #expect(clear?.title == String(localized: "Clear to Start"))
        #expect(clear?.keyEquivalent == "k")
        #expect(clear?.keyEquivalentModifierMask == [.command, .option])
        let previous = items.first { $0.action == #selector(MainSplitViewController.jumpToPreviousTerminalPrompt(_:)) }
        #expect(previous?.keyEquivalent == String(Character(UnicodeScalar(NSUpArrowFunctionKey)!)))
        #expect(previous?.keyEquivalentModifierMask == [.command, .shift, .option])
        let output = items.first { $0.action == #selector(MainSplitViewController.selectTerminalCommandOutput(_:)) }
        #expect(output?.keyEquivalent == "")
        let query = try #require(built.bar.items.first { $0.identifier == QueryMenuBuilder.identifier }?.submenu)
        let runFile = try #require(query.items.firstIndex { $0.identifier == QueryMenuBuilder.runFileIdentifier })
        #expect(query.items[runFile - 1].action == #selector(MainSplitViewController.executeQueryWithoutLimit(_:)))

        MainMenuBuilder.applyModules([], keyboard: KeyboardSettings(), to: built.bar, windowsMenu: built.windowsMenu)
        #expect(terminalItems(in: built.bar).isEmpty)
        let navigate = built.bar.items.first { $0.submenu?.title == NavigateMenuBuilder.title }?.submenu
        #expect(navigate?.items.last?.isSeparatorItem == false)

        MainMenuBuilder.applyModules([.terminal], keyboard: KeyboardSettings(), to: built.bar, windowsMenu: built.windowsMenu)
        #expect(terminalItems(in: built.bar).count == 8)
        MainMenuBuilder.applyModules([.terminal], keyboard: KeyboardSettings(), to: built.bar, windowsMenu: built.windowsMenu)
        #expect(terminalItems(in: built.bar).count == 8)
    }

    @Test("Off: Settings > Keyboard lists no terminal row")
    func offListsNoKeyboardRow() {
        let off = ShortcutCategory.allCases.flatMap { ShortcutAction.settingsRows(in: $0, enabledModules: []) }
        let on = ShortcutCategory.allCases.flatMap { ShortcutAction.settingsRows(in: $0, enabledModules: [.terminal]) }
        let terminal: [ShortcutAction] = [
            .newTerminalTab, .clearTerminal, .selectTerminalCommandOutput, .previousTerminalPrompt, .nextTerminalPrompt,
        ]
        for action in terminal {
            #expect(!off.contains(action))
            #expect(on.contains(action))
        }
    }

    @Test("Turning the module off withdraws terminal notifications and unregisters their category and handler")
    func tearDownLeavesNoNotificationResidue() async {
        let presenter = RecordingNotificationPresenter()
        let categories = NotificationCategoryRegistry(presenter: presenter)
        let router = NotificationRouter()
        let tab = UUID()
        let notifier = TerminalNotifier(
            presenter: presenter,
            authorization: NotificationAuthorization(presenter: presenter),
            categories: categories,
            router: router,
            settings: { NotificationSettings(isEnabled: true) },
            placement: { _ in TerminalNotifier.Placement(windowIsKey: false, bringForward: {}) }
        )
        #expect(!notifier.isRegistered)

        await notifier.notify(tabId: tab, tabTitle: "zsh", title: "", body: "done")?.value
        #expect(router.hasHandler(forCategory: TerminalNotifier.categoryId))

        notifier.tearDown()
        #expect(!notifier.isRegistered)
        #expect(!router.hasHandler(forCategory: TerminalNotifier.categoryId))
        #expect(!categories.allCategories.contains { $0.identifier == TerminalNotifier.categoryId })
        #expect(presenter.removedIdentifiers == [TerminalNotifier.identifier(for: tab)])
    }

    @Test("Turning the module off ends every session and stops following connections")
    func endAllLeavesNothing() {
        let sessions = TerminalSessions()
        sessions.endAll()
        #expect(sessions.isEmpty)
        #expect(!sessions.isFollowingConnections)
    }

    @Test("The module is off by default, on a Mac that ran an earlier build too")
    func offByDefault() throws {
        let suite = try EphemeralDefaults()
        AppModule.recordDefaults(in: suite.defaults, isExistingInstall: true)
        #expect(!AppModule.terminal.defaultEnabled(in: suite.defaults))
        #expect(!AppModule.enabledModules(in: suite.defaults).contains(.terminal))
    }

    @Test("Reset All Settings turns Option as Meta back off")
    func resetClearsOptionAsMeta() throws {
        let suite = try EphemeralDefaults()
        TerminalPreferences.setUsesOptionAsMeta(true, in: suite.defaults)
        TerminalPreferences.resetToDefaults(in: suite.defaults)
        #expect(!TerminalPreferences.usesOptionAsMeta(in: suite.defaults))
        #expect(suite.defaults.object(forKey: TerminalPreferences.optionAsMetaKey) == nil)
    }

    @Test("A terminal tab is transient: never saved, reopened, or listed to MCP or AppleScript")
    func tabIsTransient() {
        #expect(TabType.terminal.isTransient)
        #expect(TabType.terminal.fixedTitle == nil)
    }
}
