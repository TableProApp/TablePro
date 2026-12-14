import AppKit

extension MainSplitViewController {
    @objc func newTerminalTab(_ sender: Any?) {
        terminalCoordinator?.openTerminalShell()
    }

    @objc func openTerminalClient(_ sender: Any?) {
        guard let coordinator = terminalCoordinator, coordinator.canOpenTerminalClient() else { return }
        coordinator.openTerminalClient()
    }

    // The terminal surface answers this itself while it has focus; this reaches the selected terminal tab otherwise.
    @objc func clearTerminal(_ sender: Any?) {
        terminalCoordinator?.clearSelectedTerminal()
    }

    // Nil for an action that is not the terminal's. Open in <client> takes its title from the client the connection's
    // target allows, a title from the registry's closed set.
    func terminalMenuValidation(_ item: NSMenuItem) -> Bool? {
        switch item.action {
        case #selector(newTerminalTab(_:)):
            return terminalCoordinator != nil
        case #selector(openTerminalClient(_:)):
            let offer = terminalCoordinator?.terminalClientOffer()
            item.title = TerminalCLIRegistry.openTitle(for: offer)
            return offer != nil
        case #selector(clearTerminal(_:)):
            return terminalCoordinator?.selectedTerminalSession?.isRunning == true
        default:
            return nil
        }
    }

    // The workspace the rail names, which may not be the one the window shows.
    func terminalClientOffer(forHosted connectionId: UUID) -> TerminalCLIRegistry.Client? {
        guard AppModuleSettings.shared.isEnabled(.terminal) else { return nil }
        return workspaces.workspace(for: connectionId)?.sessionState?.coordinator.terminalClientOffer()
    }

    // Nil while the module is off, so no command reaches the terminal code.
    private var terminalCoordinator: MainContentCoordinator? {
        guard AppModuleSettings.shared.isEnabled(.terminal) else { return nil }
        return commandActions?.coordinator
    }
}
