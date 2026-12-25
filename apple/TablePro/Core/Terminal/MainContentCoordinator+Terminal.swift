import AppKit
import Foundation
import TableProFFI
import TableProTLSClientIdentity
import TableProUIModels

extension MainContentCoordinator {
    var isTerminalAvailable: Bool {
        AppModuleSettings.shared.isEnabled(.terminal)
    }

    var selectedTerminalSession: TerminalTabSession? {
        guard isTerminalAvailable, let tab = tabManager.selectedTab, tab.tabType == .terminal else { return nil }
        return TerminalSessions.shared.session(forTab: tab.id)
    }

    // The folder or the shell a local shell's tab is in, for the window's subtitle: it has nothing to do with the
    // connection's database.
    var selectedTerminalPlace: String? {
        selectedTerminalSession?.place
    }

    // The client the menu offers, read with no I/O so a validation can ask: the first one whose plan takes the
    // connection's target, as the core's own offer filters them. Nil when none does or none exists. `database` is the
    // one the client opens, the window's own when nil.
    func terminalClientOffer(database: String? = nil) -> TerminalCLIRegistry.Client? {
        guard isTerminalAvailable,
              let session = services.databaseManager.session(for: connectionId), session.reportedStatus.isConnected,
              let entry = TerminalCLIRegistry.entry(for: session)
        else { return nil }
        let target = TerminalCLIRegistry.target(for: session, engine: entry.engine, database: database ?? newTabDatabaseName)
        return entry.clients.first { client in
            (try? terminalCliCheck(target: target, flavour: client.flavour)) != nil
        }
    }

    // user@host of the server the connection's SSH tunnel ends at, read with no I/O. The database need not answer.
    var sshShellServer: String? {
        guard isTerminalAvailable, services.databaseManager.session(for: connectionId) != nil else { return nil }
        return SSHTunnelManager.shellDestination(connectionId: connectionId)
    }

    func terminalDatabase(forContainer container: String) -> String {
        Self.terminalDatabase(container: container, target: tabManager.containerTarget, browsing: browseDatabaseName)
    }

    // The database a rail entry names: its container on an engine that switches databases. A schema or the single
    // unnamed container names none, so the client opens on the database the connection browses.
    nonisolated static func terminalDatabase(
        container: String,
        target: ContainerSwitchTarget?,
        browsing: String
    ) -> String {
        guard target == .database, !container.isEmpty else { return browsing }
        return container
    }

    func canOpenTerminalClient() -> Bool {
        terminalClientOffer() != nil
    }

    func openTerminalShell() {
        guard isTerminalAvailable else { return }
        // Opened from a terminal tab, the new shell starts where that one's program last reported it was.
        let source = selectedTerminalSession
        let (size, appearance) = terminalLaunchGeometry()
        guard let ticket = TerminalSessions.shared.beginLaunch(owner: instanceId) else { return }
        Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            let directory = await source?.startingDirectoryForNewTab()
            guard self?.acceptsTerminalLaunch(ticket) == true else { return }
            do {
                let (core, wake) = try await TerminalLaunch.openShell(
                    size: size,
                    appearance: appearance,
                    directory: directory,
                    cancel: TerminalSessions.shared.cancelToken(for: ticket)
                )
                guard let self, self.acceptsTerminalLaunch(ticket) else {
                    TerminalSessions.shared.discard(core)
                    return
                }
                self.addTerminalTab(TerminalTabSession(tabId: UUID(), kind: .shell, core: core, wake: wake))
            } catch {
                guard self?.acceptsTerminalLaunch(ticket) == true else { return }
                self?.presentTerminalFailure(.failed(error.localizedDescription), client: nil)
            }
        }
    }

    // `database` is the one the client opens, the window's own when nil, and `script` the file it runs instead of its
    // prompt.
    func openTerminalClient(database requested: String? = nil, script: TerminalCliScript? = nil) {
        guard isTerminalAvailable, let session = services.databaseManager.session(for: connectionId) else { return }
        let database = requested ?? newTabDatabaseName
        guard session.reportedStatus.isConnected else {
            presentTerminalFailure(.notConnected, client: terminalClientOffer(database: database), retry: { [weak self] in
                self?.openTerminalClient(database: requested, script: script)
            })
            return
        }
        let offered = terminalClientOffer(database: database)
        let request = TerminalOpening.Request.client(database: database, script: script)
        guard !showsTerminalOpening(for: request) else { return }
        let tabId = UUID()
        let opening = terminalOpening(request, title: TerminalOpening.title(for: offered), tabId: tabId)
        guard let ticket = TerminalSessions.shared.beginLaunch(
            owner: instanceId, connectionId: connectionId, tabId: tabId, opening: opening
        ) else { return }
        tabManager.addTerminalTab(id: tabId, title: offered?.name ?? String(localized: "Terminal"))
        launchTerminalClient(session: session, ticket: ticket, client: offered, database: database, script: script, retry: { [weak self] in
            self?.openTerminalClient(database: requested, script: script)
        }) { [weak self] launch in
            guard let self else { return false }
            return self.showTerminal(TerminalTabSession(
                tabId: tabId,
                kind: .client(launch.client, connectionId: self.connectionId, database: database, script: script),
                core: launch.session,
                wake: launch.wake,
                trustAnchors: launch.trustAnchors,
                relayed: launch.relayed
            ))
        }
    }

    func openSSHShell() {
        guard isTerminalAvailable, !showsTerminalOpening(for: .sshShell) else { return }
        let tabId = UUID()
        let opening = terminalOpening(.sshShell, title: TerminalOpening.sshShellTitle, tabId: tabId)
        guard let ticket = TerminalSessions.shared.beginLaunch(
            owner: instanceId, connectionId: connectionId, tabId: tabId, isSSHShell: true, opening: opening
        ) else { return }
        tabManager.addTerminalTab(id: tabId, title: sshShellServer ?? String(localized: "SSH Shell"))
        launchSSHShell(ticket: ticket, retry: { [weak self] in
            self?.openSSHShell()
        }) { [weak self] launch in
            guard let self else { return false }
            return self.showTerminal(TerminalTabSession(
                tabId: tabId,
                kind: .sshShell(connectionId: self.connectionId, server: launch.server),
                core: launch.session,
                wake: launch.wake,
                connectionLost: launch.connectionLost
            ))
        }
    }

    // Asking again for a program still starting shows its tab rather than start a second one.
    private func showsTerminalOpening(for request: TerminalOpening.Request) -> Bool {
        guard let tabId = TerminalSessions.shared.openingTab(owner: instanceId, for: request),
              tabManager.tabs.contains(where: { $0.id == tabId })
        else { return false }
        tabManager.selectedTabId = tabId
        return true
    }

    // The tab a launch opened goes with it when no program came: failed, cancelled, or its connection closed. The user
    // is back on the tab they asked from, unless they moved on since.
    func terminalOpening(
        _ request: TerminalOpening.Request, title: String, tabId: UUID
    ) -> TerminalOpening {
        let askedFrom = tabManager.selectedTabId
        return TerminalOpening(request: request, title: title) { [weak self] in
            guard let self, !self.isTearingDown, TerminalSessions.shared.session(forTab: tabId) == nil else { return }
            if self.tabManager.selectedTabId == tabId, let askedFrom,
               self.tabManager.visibleTabs.contains(where: { $0.id == askedFrom }) {
                self.tabManager.selectedTabId = askedFrom
            }
            self.tabManager.closeTab(id: tabId)
        }
    }

    // A Reopen keeps the ended program's output on screen while the next one starts.
    private func beginReopen(_ session: TerminalTabSession, title: String, isSSHShell: Bool = false) -> UUID? {
        let opening = TerminalOpening(title: title) { [weak session] in
            session?.opening = nil
        }
        guard let ticket = TerminalSessions.shared.beginLaunch(
            owner: instanceId, connectionId: connectionId, tabId: session.tabId, isSSHShell: isSSHShell, opening: opening
        ) else { return nil }
        session.opening = opening
        return ticket
    }

    // The same program again in the same tab, its checks and Safe Mode included.
    // Only from an ended program, and only the revision it ended at: a result for a tab reopened since is closed.
    func reopenTerminal(tabId: UUID) {
        guard isTerminalAvailable, let tabSession = TerminalSessions.shared.session(forTab: tabId), !tabSession.isRunning
        else { return }
        let revision = tabSession.revision
        let stillEnded: @MainActor () -> Bool = {
            TerminalSessions.shared.session(forTab: tabId) === tabSession && tabSession.revision == revision
                && !tabSession.isRunning
        }
        switch tabSession.kind {
        case .shell:
            let (size, appearance) = terminalLaunchGeometry()
            guard let ticket = TerminalSessions.shared.beginLaunch(owner: instanceId, tabId: tabId) else { return }
            Task { [weak self] in
                defer { TerminalSessions.shared.finishLaunch(ticket) }
                guard self?.acceptsTerminalLaunch(ticket) == true, stillEnded() else { return }
                do {
                    let (core, wake) = try await TerminalLaunch.openShell(
                        size: size, appearance: appearance, cancel: TerminalSessions.shared.cancelToken(for: ticket)
                    )
                    guard self?.acceptsTerminalLaunch(ticket) == true, stillEnded() else {
                        TerminalSessions.shared.discard(core)
                        return
                    }
                    tabSession.replace(core: core, wake: wake, trustAnchors: nil)
                } catch {
                    guard self?.acceptsTerminalLaunch(ticket) == true else { return }
                    self?.presentTerminalFailure(.failed(error.localizedDescription), client: nil, retry: { [weak self] in
                        self?.reopenTerminal(tabId: tabId)
                    })
                }
            }
        case .client(let client, _, let database, let script):
            guard let session = services.databaseManager.session(for: connectionId), session.reportedStatus.isConnected else {
                presentTerminalFailure(.notConnected, client: client, retry: { [weak self] in
                    self?.reopenTerminal(tabId: tabId)
                })
                return
            }
            guard let ticket = beginReopen(tabSession, title: TerminalOpening.title(for: client)) else { return }
            launchTerminalClient(
                session: session, ticket: ticket, client: client, only: client, database: database, script: script,
                retry: { [weak self] in
                    self?.reopenTerminal(tabId: tabId)
                }
            ) { launch in
                guard stillEnded() else { return false }
                tabSession.replace(
                    core: launch.session,
                    wake: launch.wake,
                    trustAnchors: launch.trustAnchors,
                    relayed: launch.relayed
                )
                return true
            }
        case .sshShell:
            guard let ticket = beginReopen(tabSession, title: TerminalOpening.sshShellTitle, isSSHShell: true) else { return }
            let connectionId = connectionId
            launchSSHShell(ticket: ticket, retry: { [weak self] in
                self?.reopenTerminal(tabId: tabId)
            }) { launch in
                guard stillEnded() else { return false }
                tabSession.replace(
                    core: launch.session,
                    wake: launch.wake,
                    trustAnchors: nil,
                    kind: .sshShell(connectionId: connectionId, server: launch.server),
                    connectionLost: launch.connectionLost
                )
                return true
            }
        }
    }

    // Wanted while the module is on, the ticket stands and the connection is not closing, whatever its database does.
    private func launchSSHShell(
        ticket: UUID,
        retry: @escaping @MainActor () -> Void,
        accept: @escaping @MainActor (TerminalSSHShellLauncher.Launch) -> Bool
    ) {
        let (size, appearance) = terminalLaunchGeometry()
        let launcher = TerminalSSHShellLauncher(dependencies: .live(gate: executionGate))
        let connection = services.databaseManager.session(for: connectionId)?.connection ?? connection
        let stillWanted: @MainActor () -> Bool = { [weak self] in
            guard let self, self.acceptsTerminalLaunch(ticket) else { return false }
            return self.services.databaseManager.admitsSSHShell(connectionId: connection.id)
        }
        Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            do {
                let launch = try await launcher.launch(
                    connection: connection, size: size, appearance: appearance,
                    cancelToken: { TerminalSessions.shared.cancelToken(for: ticket) }, stillWanted: stillWanted
                )
                guard stillWanted(), accept(launch) else {
                    TerminalSessions.shared.discard(launch.session)
                    return
                }
            } catch {
                guard self?.acceptsTerminalLaunch(ticket) == true else { return }
                self?.presentTerminalFailure(TerminalSSHShellLauncher.failure(error), client: nil, retry: retry)
            }
        }
    }

    // Wanted while the module is on and the ticket stands, and the database manager admits it.
    private func launchTerminalClient(
        session: ConnectionSession,
        ticket: UUID,
        client: TerminalCLIRegistry.Client?,
        only: TerminalCLIRegistry.Client? = nil,
        database: String,
        script: TerminalCliScript?,
        retry: (@MainActor () -> Void)? = nil,
        accept: @escaping @MainActor (TerminalCLILauncher.Launch) -> Bool
    ) {
        let (size, appearance) = terminalLaunchGeometry()
        let launcher = TerminalCLILauncher(dependencies: .live(gate: executionGate))
        let connectionId = connectionId
        let generation = session.driverGeneration
        let relayPort = TerminalCLIRegistry.relayPort(of: session)
        let stillWanted: @MainActor () -> Bool = { [weak self] in
            guard let self, self.acceptsTerminalLaunch(ticket) else { return false }
            return self.services.databaseManager.admitsTerminalLaunch(
                connectionId: connectionId, generation: generation, relayPort: relayPort
            )
        }
        Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            do {
                let launch = try await launcher.launch(
                    session: session, size: size, appearance: appearance, only: only, database: database, script: script,
                    cancelToken: { TerminalSessions.shared.cancelToken(for: ticket) }, stillWanted: stillWanted
                )
                guard stillWanted(), accept(launch) else {
                    TerminalSessions.shared.discard(launch.session)
                    launch.trustAnchors?.remove()
                    return
                }
            } catch let failure as TerminalLaunchFailure {
                guard self?.acceptsTerminalLaunch(ticket) == true else { return }
                self?.presentTerminalFailure(failure, client: client, retry: retry)
            } catch {
                guard self?.acceptsTerminalLaunch(ticket) == true else { return }
                self?.presentTerminalFailure(.failed(error.localizedDescription), client: client, retry: retry)
            }
        }
    }

    // The module is on, the window has not begun closing and nothing withdrew the launch.
    private func acceptsTerminalLaunch(_ ticket: UUID) -> Bool {
        isTerminalAvailable && !isTearingDown && TerminalSessions.shared.isLaunchCurrent(ticket)
    }

    private func terminalLaunchGeometry() -> (TerminalSize, NSAppearance) {
        TerminalLaunch.geometry(in: contentWindow)
    }

    // Not a user close: nothing goes to Reopen Closed Tab and the saved tab set is left alone.
    func closeTerminalTabs() {
        let ids = tabManager.tabs.filter { $0.tabType == .terminal }.map(\.id)
        for id in ids {
            tabManager.closeTab(id: id)
            TerminalSessions.shared.end(tabId: id)
        }
    }

    // In a new tab, for a program that started with none.
    func addTerminalTab(_ session: TerminalTabSession) {
        tabManager.addTerminalTab(id: session.tabId, title: session.title)
        showTerminal(session)
    }

    // In its tab, which said the program was starting until now. False when that tab is gone.
    @discardableResult
    private func showTerminal(_ session: TerminalTabSession) -> Bool {
        let tabId = session.tabId
        guard tabManager.tabs.contains(where: { $0.id == tabId }) else { return false }
        TerminalSessions.shared.register(session)
        session.onTitleChange = { [weak self] title in
            self?.tabManager.setTerminalTitle(title, forTab: tabId)
        }
        session.onPlaceChange = { [weak self] in
            self?.splitViewController?.applyWindowTitle()
        }
        tabManager.setTerminalTitle(session.title, forTab: tabId)
        tabManager.markTabRenamed(tabId)
        return true
    }

    // Try Again runs what failed: a Reopen retries in its own tab, a new open opens anew.
    private func presentTerminalFailure(
        _ failure: TerminalLaunchFailure,
        client: TerminalCLIRegistry.Client?,
        retry: (@MainActor () -> Void)? = nil
    ) {
        guard let presentation = failure.presentation(for: client) else { return }
        let connection = connection
        AlertHelper.showError(presentation, window: contentWindow) { [weak self] action in
            switch action {
            case .retry:
                if let retry {
                    retry()
                } else if client == nil {
                    self?.openTerminalShell()
                } else {
                    self?.openTerminalClient()
                }
            default:
                RecoveryActionPerformer.perform(action, connection: connection)
            }
        }
    }
}

extension DatabaseManager {
    // A launch opens on the driver and relay it began on: a reconnect gives the session a new driver, and its client
    // opens again from the new one. A disconnect ends the clients before it closes the tunnel, so one admitted while
    // it runs would dial a closing relay.
    func admitsTerminalLaunch(connectionId: UUID, generation: UUID, relayPort: UInt16?) -> Bool {
        guard !disconnectsInFlight.contains(connectionId), let current = session(for: connectionId) else { return false }
        return current.driverGeneration == generation && current.reportedStatus.isConnected
            && TerminalCLIRegistry.relayHolds(relayPort, in: current)
    }

    // A disconnect ends the connection's shells before it closes the tunnel, so one admitted while it runs would outlive
    // them.
    func admitsSSHShell(connectionId: UUID) -> Bool {
        !disconnectsInFlight.contains(connectionId) && session(for: connectionId) != nil
    }
}
