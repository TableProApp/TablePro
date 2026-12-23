import AppKit
import TableProFFI

extension MainSplitViewController {
    @objc func newTerminalTab(_ sender: Any?) {
        terminalCoordinator?.openTerminalShell()
    }

    @objc func openTerminalClient(_ sender: Any?) {
        guard let coordinator = terminalCoordinator, coordinator.canOpenTerminalClient() else { return }
        coordinator.openTerminalClient()
    }

    @objc func openSSHShell(_ sender: Any?) {
        guard let coordinator = terminalCoordinator else {
            guard let workspace = workspaces.selected, offersServerShell(for: workspace) else { return }
            openServerShell(for: workspace.connectionId)
            return
        }
        guard coordinator.sshShellServer != nil else { return }
        coordinator.openSSHShell()
    }

    @objc func runFileInTerminalClient(_ sender: Any?) {
        terminalCoordinator?.runFileInClient()
    }

    // The terminal surface answers this itself while it has focus; this reaches the selected terminal tab otherwise.
    @objc func clearTerminal(_ sender: Any?) {
        shownTerminal?.core.clear()
    }

    @objc func selectTerminalCommandOutput(_ sender: Any?) {
        shownTerminal?.selectLastCommandOutput()
    }

    @objc func jumpToPreviousTerminalPrompt(_ sender: Any?) {
        shownTerminal?.jumpToPrompt(by: -1)
    }

    @objc func jumpToNextTerminalPrompt(_ sender: Any?) {
        shownTerminal?.jumpToPrompt(by: 1)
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
            return terminalCoordinator?.sshShellServer != nil || workspaces.selected.map(offersServerShell(for:)) == true
        case #selector(runFileInTerminalClient(_:)):
            item.title = TerminalCLIRegistry.runFileTitle(for: terminalCoordinator?.runFileOffer())
            item.isHidden = terminalCoordinator?.clientTakesNoFile == true
            return terminalCoordinator?.canRunFileInClient() == true
        case #selector(clearTerminal(_:)):
            return shownTerminal?.isRunning == true
        case #selector(selectTerminalCommandOutput(_:)),
             #selector(jumpToPreviousTerminalPrompt(_:)),
             #selector(jumpToNextTerminalPrompt(_:)):
            return shownTerminal?.hasPromptMarks == true
        default:
            return terminalFindValidation(item.action)
        }
    }

    // While a terminal tab is selected, Find reads its screen and scrollback, wherever the keyboard is in the window.
    private func terminalFindValidation(_ action: Selector?) -> Bool? {
        guard let session = findableTerminal else { return nil }
        switch action {
        case #selector(performFind(_:)):
            return true
        case #selector(findNext(_:)), #selector(findPrevious(_:)):
            return !session.findTerm.isEmpty
        case #selector(useSelectionForFind(_:)):
            return session.core.hasSelection()
        default:
            return nil
        }
    }

    // The terminal the find commands act on, or nil when another kind of tab, or a terminal still starting, shows.
    var findableTerminal: TerminalTabSession? {
        guard let session = shownTerminal, session.finder != nil else { return nil }
        return session
    }

    // The selected tab's, or the shell a connection whose database is down shows in place of its tabs.
    private var shownTerminal: TerminalTabSession? {
        if let coordinator = terminalCoordinator { return coordinator.selectedTerminalSession }
        guard case .unavailable = currentPane else { return nil }
        return workspaces.selected?.serverShell.session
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

    // In a tab while the workspace shows its tabs, else in the pane that says its database is unavailable.
    func offersSSHShell(forHosted workspace: WorkspaceID) -> Bool {
        guard let hosted = workspaces.workspace(for: workspace.connectionId) else { return false }
        guard hosted.resolvedPane == .content else { return offersServerShell(for: hosted) }
        return hostedTerminalCoordinator(for: workspace.connectionId)?.sshShellServer != nil
    }

    func openSSHShell(forHosted workspace: WorkspaceID) {
        guard offersSSHShell(forHosted: workspace),
              let hosted = workspaces.workspace(for: workspace.connectionId)
        else { return }
        guard hosted.resolvedPane == .content else {
            openServerShell(for: workspace.connectionId)
            return
        }
        hostedTerminalCoordinator(for: workspace.connectionId)?.openSSHShell()
    }

    // One at a time: the pane has room for one, and it offers its own Reopen.
    private func offersServerShell(for workspace: ConnectionWorkspace) -> Bool {
        guard AppModuleSettings.shared.isEnabled(.terminal), !workspace.serverShell.isShown,
              case .unavailable(let reason) = workspace.resolvedPane, let connection = workspace.connection
        else { return false }
        return Self.canOpenServerShell(for: reason, on: connection)
    }

    // A connection opened from a link has no saved record, so its Safe Mode level could not be read with no session.
    static func canOpenServerShell(for reason: ConnectionUnavailableReason, on connection: DatabaseConnection) -> Bool {
        guard ServerShell.isOffered(for: reason, on: connection) else { return false }
        if case .unknown = DatabaseManager.shared.connectionState(connection.id) { return false }
        return true
    }

    func openServerShell(for connectionId: UUID) {
        guard let workspace = workspaces.workspace(for: connectionId), let connection = workspace.connection else { return }
        workspace.serverShell.open(on: connection, in: view.window, again: { [weak self] in
            self?.openServerShell(for: connectionId)
        }, onOpen: { [weak self, weak workspace] in
            guard let self, let workspace else { return }
            self.moveServerShellToTab(of: workspace)
        })
    }

    func moveServerShellToTab(of workspace: ConnectionWorkspace) {
        guard workspace.resolvedPane == .content, let coordinator = workspace.sessionState?.coordinator,
              let session = workspace.serverShell.takeForTab()
        else { return }
        coordinator.addTerminalTab(session)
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
