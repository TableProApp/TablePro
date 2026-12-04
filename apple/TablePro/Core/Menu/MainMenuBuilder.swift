//
//  MainMenuBuilder.swift
//  TablePro
//

import AppKit
import Carbon.HIToolbox
import Combine

/// AppKit adds items of its own to whichever menus are registered as the Services, Window and
/// Help menus, so building keeps them apart and only `install` registers them.
@MainActor
struct BuiltMainMenu {
    let bar: NSMenu
    let servicesMenu: NSMenu
    let windowsMenu: NSMenu?
    let helpMenu: NSMenu?
}

// Menu order follows the macOS HIG: the app menu, File, Edit, View, the app's own menus, then Window and Help.
@MainActor
enum MainMenuBuilder {
    static func build(keyboard: KeyboardSettings) -> BuiltMainMenu {
        build(keyboard: keyboard, modules: AppModuleSettings.shared.enabledModules)
    }

    static func build(keyboard: KeyboardSettings, modules: Set<AppModule>) -> BuiltMainMenu {
        let services = NSMenu(title: String(localized: "Services"))
        let window = WindowMenuBuilder.build(keyboard: keyboard)
        let help = HelpMenuBuilder.build()

        let bar = NSMenu()
        bar.addItem(AppMenuBuilder.build(servicesMenu: services))
        bar.addItem(FileMenuBuilder.build(keyboard: keyboard))
        bar.addItem(EditMenuBuilder.build(keyboard: keyboard))
        bar.addItem(ViewMenuBuilder.build(keyboard: keyboard))
        bar.addItem(DatabaseMenuBuilder.build(keyboard: keyboard, modules: modules))
        bar.addItem(QueryMenuBuilder.build(keyboard: keyboard))
        if modules.contains(.routineDebugger) {
            bar.addItem(DebugMenuBuilder.build(keyboard: keyboard))
        }
        bar.addItem(window)
        bar.addItem(help)

        return BuiltMainMenu(
            bar: bar,
            servicesMenu: services,
            windowsMenu: window.submenu,
            helpMenu: help.submenu
        )
    }

    static func install(keyboard: KeyboardSettings) {
        let built = build(keyboard: keyboard)
        NSApp.servicesMenu = built.servicesMenu
        NSApp.windowsMenu = built.windowsMenu
        NSApp.helpMenu = built.helpMenu
        NSApp.mainMenu = built.bar
    }

    // Adds or removes a module's menu in the installed bar; rebuilding the bar would orphan the Window menu's window list.
    static func applyModules(
        _ modules: Set<AppModule>,
        keyboard: KeyboardSettings,
        to bar: NSMenu,
        windowsMenu: NSMenu?
    ) {
        if let database = bar.items.first(where: { $0.identifier == DatabaseMenuBuilder.identifier })?.submenu {
            DatabaseMenuBuilder.applyModules(modules, to: database)
        }
        let existing = bar.items.first { $0.identifier == DebugMenuBuilder.identifier }
        switch (modules.contains(.routineDebugger), existing) {
        case (true, nil):
            let index = bar.items.firstIndex { $0.submenu != nil && $0.submenu === windowsMenu } ?? bar.items.count
            bar.insertItem(DebugMenuBuilder.build(keyboard: keyboard), at: index)
        case (false, let item?):
            bar.removeItem(item)
        default:
            return
        }
    }

    // One function computes the bar's equivalents: a rebind, a settings sync, a focus or key-window change and a layout switch all route here, so no two writers disagree.
    static func syncKeyEquivalents() {
        syncKeyEquivalents(keyboard: AppSettingsManager.shared.keyboard)
    }

    static func syncKeyEquivalents(keyboard: KeyboardSettings) {
        guard let menu = NSApp.mainMenu else { return }
        let keyWindow = NSApp.keyWindow
        syncKeyEquivalents(
            keyboard: keyboard,
            actions: keyWindowCommandActions(),
            keyWindowHasTabs: keyWindow?.contentViewController is MainSplitViewController
                || (keyWindow?.tabbedWindows?.count ?? 0) > 1,
            to: menu
        )
    }

    /// Every window, not only a connection window, changes which key equivalents hold. Settings and
    /// the connection form hold no tabs of either kind, and a Control-Tab left bound there would
    /// swallow the chord that moves focus out of their multi-line text fields.
    static func syncKeyEquivalentsOnKeyWindowChange() {
        NotificationCenter.default.addObserver(
            forName: NSWindow.didBecomeKeyNotification,
            object: nil,
            queue: .main
        ) { _ in
            MainActor.assumeIsolated { syncKeyEquivalents() }
        }
    }

    // A layout switch changes what every bound key types with no settings write, so the refresh a rebind runs has to run here too.
    static func syncKeyEquivalentsOnKeyboardLayoutChange() {
        DistributedNotificationCenter.default().addObserver(
            forName: Notification.Name(kTISNotifySelectedKeyboardInputSourceChanged as String),
            object: nil,
            queue: .main
        ) { _ in
            MainActor.assumeIsolated {
                guard let source = KeyboardLayout.selectedInputSource(), KeyboardLayout.select(source) else { return }
                syncKeyEquivalents()
                AppEvents.shared.keyboardSettingsChanged.send(())
                AppSettingsManager.shared.keyboardSlice.republish()
            }
        }
    }

    /// `actions` is nil whenever the key window owns none (the welcome window, Settings,
    /// a window that is still connecting, or no key window at all). Nothing yields then,
    /// which restores every key equivalent a text field had stripped.
    ///
    /// The one exception is Control-Tab. It has something to switch only in a connection window or
    /// in a window tab group; anywhere else it yields, because a disabled item still takes the
    /// chord, and in a text view Control-Tab is the way to the next control. A connection window
    /// counts whether or not its session is up yet: its command actions arrive with the session,
    /// and nothing re-syncs the menu at that moment.
    static func syncKeyEquivalents(
        keyboard: KeyboardSettings,
        actions: MainContentCommandActions?,
        keyWindowHasTabs: Bool = true,
        to menu: NSMenu
    ) {
        MainMenuKeyEquivalentSync.applyTextInputYield(
            keyboard: keyboard,
            yields: { action, key in
                if action.switchesRecentTabs {
                    return !keyWindowHasTabs
                }
                return actions?.yieldsToFocusedTextInput(action, boundKey: key) ?? false
            },
            to: menu
        )
    }

    private static func keyWindowCommandActions() -> MainContentCommandActions? {
        guard let window = NSApp.keyWindow else { return nil }
        return MainContentCoordinator.coordinator(forWindow: window)?.commandActions
    }
}
