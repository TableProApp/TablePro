import AppKit

// The one writer of a module's state outside tests: the Plugins pane and Reset All Settings, both a click in TablePro.
@MainActor
enum AppModuleActivation {
    static func setEnabled(_ enabled: Bool, for module: AppModule, settings: AppModuleSettings = .shared) {
        guard settings.isEnabled(module) != enabled else { return }
        settings.setEnabled(enabled, for: module)
        if let bar = NSApp.mainMenu {
            MainMenuBuilder.applyModules(
                settings.enabledModules,
                keyboard: AppSettingsManager.shared.keyboard,
                to: bar,
                windowsMenu: NSApp.windowsMenu
            )
            MainMenuBuilder.syncKeyEquivalents()
        }
        MainWindowToolbar.applyModuleChange()
        if !enabled {
            stopWork(of: module)
        } else if module == .terminal {
            Task { await TerminalCredentialRoot.sweep() }
        }
    }

    static func resetToDefaults(settings: AppModuleSettings = .shared) {
        for module in AppModule.allCases {
            setEnabled(settings.defaultEnabled(module), for: module, settings: settings)
        }
    }

    private static func stopWork(of module: AppModule) {
        switch module {
        case .routineDebugger:
            Task { await RoutineDebugSessions.shared.stopAll() }
        case .liveMessages:
            LiveMessageSessions.shared.endAll(closingTabs: true)
        case .compareSync:
            CompareSyncRunRegistry.shared.endAll()
        case .terminal:
            TerminalSessions.shared.endAll(closingTabs: true)
            TerminalNotifier.shared.tearDown()
        }
    }
}
