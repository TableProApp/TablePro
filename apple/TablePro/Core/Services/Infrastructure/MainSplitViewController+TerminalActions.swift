import AppKit

extension MainSplitViewController {
    @objc func newTerminalTab(_ sender: Any?) {
        terminalCoordinator?.openTerminalShell()
    }

    @objc func openTerminalClient(_ sender: Any?) {
        guard let coordinator = terminalCoordinator, coordinator.canOpenTerminalClient() else { return }
        coordinator.openTerminalClient()
    }

    @objc func openSSHShell(_ sender: Any?) {
        guard let coordinator = terminalCoordinator, coordinator.sshShellServer != nil else { return }
        coordinator.openSSHShell()
    }

    @objc func runFileInTerminalClient(_ sender: Any?) {
        terminalCoordinator?.runFileInClient()
    }

    // The terminal surface answers this itself while it has focus; this reaches the selected terminal tab otherwise.
    @objc func clearTerminal(_ sender: Any?) {
        terminalCoordinator?.clearSelectedTerminal()
    }

    @objc func selectTerminalCommandOutput(_ sender: Any?) {
        terminalCoordinator?.selectedTerminalSession?.selectLastCommandOutput()
    }

    @objc func jumpToPreviousTerminalPrompt(_ sender: Any?) {
        terminalCoordinator?.selectedTerminalSession?.jumpToPrompt(by: -1)
    }

    @objc func jumpToNextTerminalPrompt(_ sender: Any?) {
        terminalCoordinator?.selectedTerminalSession?.jumpToPrompt(by: 1)
    }

    // Nil for an action that is not the terminal's. Open in <client> and Run File in <client> take their titles from the
    // client the connection's target allows, from the registry's closed sets.
    func terminalMenuValidation(_ item: NSMenuItem) -> Bool? {
        switch item.action {
        case #selector(newTerminalTab(_:)):
            return terminalCoordinator != nil
        case #selector(openTerminalClient(_:)):
            let offer = terminalCoordinator?.terminalClientOffer()
            item.title = TerminalCLIRegistry.openTitle(for: offer)
            return offer != nil
        case #selector(openSSHShell(_:)):
            return terminalCoordinator?.sshShellServer != nil
        case #selector(runFileInTerminalClient(_:)):
            item.title = TerminalCLIRegistry.runFileTitle(for: terminalCoordinator?.runFileOffer())
            item.isHidden = terminalCoordinator?.clientTakesNoFile == true
            return terminalCoordinator?.canRunFileInClient() == true
        case #selector(clearTerminal(_:)):
            return terminalCoordinator?.selectedTerminalSession?.isRunning == true
        case #selector(selectTerminalCommandOutput(_:)),
             #selector(jumpToPreviousTerminalPrompt(_:)),
             #selector(jumpToNextTerminalPrompt(_:)):
            return terminalCoordinator?.selectedTerminalSession?.hasPromptMarks == true
        default:
            return nil
        }
    }

    // A rail entry's client: its own connection's workspace, which the window may not show, and the database the entry
    // names, which its connection may not browse.
    func terminalClientOffer(forHosted workspace: WorkspaceID) -> TerminalCLIRegistry.Client? {
        guard let coordinator = hostedTerminalCoordinator(for: workspace.connectionId) else { return nil }
        return coordinator.terminalClientOffer(database: coordinator.terminalDatabase(forContainer: workspace.container))
    }

    // Asked again here, since the menu may have stayed open while the connection changed.
    func openTerminalClient(forHosted workspace: WorkspaceID) {
        guard let coordinator = hostedTerminalCoordinator(for: workspace.connectionId) else { return }
        let database = coordinator.terminalDatabase(forContainer: workspace.container)
        guard coordinator.terminalClientOffer(database: database) != nil else { return }
        coordinator.openTerminalClient(database: database)
    }

    // Only while the workspace shows its tabs, or the shell would open behind the pane that says it is unavailable.
    func offersSSHShell(forHosted workspace: WorkspaceID) -> Bool {
        workspaces.workspace(for: workspace.connectionId)?.resolvedPane == .content
            && hostedTerminalCoordinator(for: workspace.connectionId)?.sshShellServer != nil
    }

    func openSSHShell(forHosted workspace: WorkspaceID) {
        guard offersSSHShell(forHosted: workspace) else { return }
        hostedTerminalCoordinator(for: workspace.connectionId)?.openSSHShell()
    }

    private func hostedTerminalCoordinator(for connectionId: UUID) -> MainContentCoordinator? {
        guard AppModuleSettings.shared.isEnabled(.terminal) else { return nil }
        return workspaces.workspace(for: connectionId)?.sessionState?.coordinator
    }

    // Nil while the module is off or the workspace shows no tabs, so no command reaches the terminal code.
    private var terminalCoordinator: MainContentCoordinator? {
        guard AppModuleSettings.shared.isEnabled(.terminal), currentPane == .content else { return nil }
        return commandActions?.coordinator
    }
}
