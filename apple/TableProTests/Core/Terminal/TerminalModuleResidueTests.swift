import AppKit
import Foundation
@testable import TablePro
import Testing

// An off module leaves nothing behind (apple/AGENTS.md, Scope): no terminal command in the menu bar, no Keyboard row,
// no registry entry and no subscription.
@MainActor
struct TerminalModuleResidueTests {
    private static let actions: Set<Selector> = [
        #selector(MainSplitViewController.newTerminalTab(_:)),
        #selector(MainSplitViewController.openTerminalClient(_:)),
        #selector(MainSplitViewController.clearTerminal(_:)),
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

    @Test("On: New Terminal Tab, Clear to Start and Open in a client exist, and turning the module off removes them")
    func togglesWithModule() {
        let built = MainMenuBuilder.build(keyboard: KeyboardSettings(), modules: [.terminal])
        let items = terminalItems(in: built.bar)
        #expect(items.count == 3)
        let newTab = items.first { $0.action == #selector(MainSplitViewController.newTerminalTab(_:)) }
        #expect(newTab?.keyEquivalent == "t")
        #expect(newTab?.keyEquivalentModifierMask == [.command, .control])
        let clear = items.first { $0.action == #selector(MainSplitViewController.clearTerminal(_:)) }
        #expect(clear?.title == String(localized: "Clear to Start"))
        #expect(clear?.keyEquivalent == "k")
        #expect(clear?.keyEquivalentModifierMask == [.command, .option])

        MainMenuBuilder.applyModules([], keyboard: KeyboardSettings(), to: built.bar, windowsMenu: built.windowsMenu)
        #expect(terminalItems(in: built.bar).isEmpty)

        MainMenuBuilder.applyModules([.terminal], keyboard: KeyboardSettings(), to: built.bar, windowsMenu: built.windowsMenu)
        #expect(terminalItems(in: built.bar).count == 3)
    }

    @Test("Off: Settings > Keyboard lists no terminal row")
    func offListsNoKeyboardRow() {
        let off = ShortcutCategory.allCases.flatMap { ShortcutAction.settingsRows(in: $0, enabledModules: []) }
        let on = ShortcutCategory.allCases.flatMap { ShortcutAction.settingsRows(in: $0, enabledModules: [.terminal]) }
        #expect(!off.contains(.newTerminalTab))
        #expect(!off.contains(.clearTerminal))
        #expect(on.contains(.newTerminalTab))
        #expect(on.contains(.clearTerminal))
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
