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

    // The client the menu offers, read with no I/O so a validation can ask: the first one whose plan takes the
    // connection's target, as the core's own offer filters them. Nil when none does or none exists.
    func terminalClientOffer() -> TerminalCLIRegistry.Client? {
        guard isTerminalAvailable,
              let session = services.databaseManager.session(for: connectionId), session.reportedStatus.isConnected,
              let entry = TerminalCLIRegistry.entry(for: connection.type, serverVersion: session.driver?.serverVersion)
        else { return nil }
        let target = TerminalCLIRegistry.target(for: session.effectiveConnection ?? session.connection, engine: entry.engine)
        return entry.clients.first { client in
            (try? terminalCliCheck(target: target, flavour: client.flavour)) != nil
        }
    }

    func canOpenTerminalClient() -> Bool {
        terminalClientOffer() != nil
    }

    func openTerminalShell() {
        guard isTerminalAvailable else { return }
        let (size, appearance) = terminalLaunchGeometry()
        let ticket = TerminalSessions.shared.beginLaunch()
        Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            do {
                let (core, wake) = try await TerminalLaunch.openShell(size: size, appearance: appearance)
                guard let self, self.isTerminalAvailable, TerminalSessions.shared.isLaunchCurrent(ticket) else {
                    core.close()
                    return
                }
                self.addTerminalTab(TerminalTabSession(tabId: UUID(), kind: .shell, core: core, wake: wake))
            } catch {
                self?.presentTerminalFailure(.failed(error.localizedDescription), client: nil)
            }
        }
    }

    func openTerminalClient() {
        guard isTerminalAvailable, let session = services.databaseManager.session(for: connectionId) else { return }
        guard session.reportedStatus.isConnected else {
            presentTerminalFailure(.notConnected, client: terminalClientOffer())
            return
        }
        let offered = terminalClientOffer()
        let ticket = TerminalSessions.shared.beginLaunch(connectionId: connectionId)
        launchTerminalClient(session: session, ticket: ticket, client: offered) { [weak self] launch in
            guard let self else { return false }
            self.addTerminalTab(TerminalTabSession(
                tabId: UUID(),
                kind: .client(launch.client, connectionId: self.connectionId),
                core: launch.session,
                wake: launch.wake,
                trustAnchors: launch.trustAnchors
            ))
            return true
        }
    }

    // The same program again in the same tab, its checks and Safe Mode included.
    func reopenTerminal(tabId: UUID) {
        guard isTerminalAvailable, let tabSession = TerminalSessions.shared.session(forTab: tabId) else { return }
        switch tabSession.kind {
        case .shell:
            let (size, appearance) = terminalLaunchGeometry()
            let ticket = TerminalSessions.shared.beginLaunch(tabId: tabId)
            Task { [weak self] in
                defer { TerminalSessions.shared.finishLaunch(ticket) }
                do {
                    let (core, wake) = try await TerminalLaunch.openShell(size: size, appearance: appearance)
                    guard self?.isTerminalAvailable == true, TerminalSessions.shared.isLaunchCurrent(ticket),
                          TerminalSessions.shared.session(forTab: tabId) === tabSession
                    else {
                        core.close()
                        return
                    }
                    tabSession.replace(core: core, wake: wake, trustAnchors: nil)
                } catch {
                    self?.presentTerminalFailure(.failed(error.localizedDescription), client: nil)
                }
            }
        case .client(let client, _):
            guard let session = services.databaseManager.session(for: connectionId), session.reportedStatus.isConnected else {
                presentTerminalFailure(.notConnected, client: client)
                return
            }
            let ticket = TerminalSessions.shared.beginLaunch(connectionId: connectionId, tabId: tabId)
            launchTerminalClient(session: session, ticket: ticket, client: client) { launch in
                guard TerminalSessions.shared.session(forTab: tabId) === tabSession else { return false }
                tabSession.replace(core: launch.session, wake: launch.wake, trustAnchors: launch.trustAnchors)
                return true
            }
        }
    }

    // Wanted while the module is on, the ticket stands and the session is the one the launch began on: a reconnect
    // gives the session a new driver, and its client opens again from the new one.
    private func launchTerminalClient(
        session: ConnectionSession,
        ticket: UUID,
        client: TerminalCLIRegistry.Client?,
        accept: @escaping @MainActor (TerminalCLILauncher.Launch) -> Bool
    ) {
        let (size, appearance) = terminalLaunchGeometry()
        let launcher = TerminalCLILauncher(dependencies: .live(gate: executionGate))
        let connectionId = connectionId
        let generation = session.driverGeneration
        let stillWanted: @MainActor () -> Bool = { [weak self] in
            guard let self, self.isTerminalAvailable, TerminalSessions.shared.isLaunchCurrent(ticket),
                  let current = self.services.databaseManager.session(for: connectionId)
            else { return false }
            return current.driverGeneration == generation && current.reportedStatus.isConnected
        }
        Task { [weak self] in
            defer { TerminalSessions.shared.finishLaunch(ticket) }
            do {
                let launch = try await launcher.launch(
                    session: session, size: size, appearance: appearance, stillWanted: stillWanted
                )
                guard stillWanted(), accept(launch) else {
                    launch.session.close()
                    launch.trustAnchors?.remove()
                    return
                }
            } catch let failure as TerminalLaunchFailure {
                self?.presentTerminalFailure(failure, client: client)
            } catch {
                self?.presentTerminalFailure(.failed(error.localizedDescription), client: client)
            }
        }
    }

    private func terminalLaunchGeometry() -> (TerminalSize, NSAppearance) {
        let window = contentWindow
        let size = TerminalLaunch.size(fitting: window?.contentLayoutRect.size, scale: window?.backingScaleFactor ?? 2)
        return (size, window?.effectiveAppearance ?? NSApp.effectiveAppearance)
    }

    func clearSelectedTerminal() {
        selectedTerminalSession?.core.clear()
    }

    // Not a user close: nothing goes to Reopen Closed Tab and the saved tab set is left alone.
    func closeTerminalTabs() {
        let ids = tabManager.tabs.filter { $0.tabType == .terminal }.map(\.id)
        for id in ids {
            tabManager.closeTab(id: id)
            TerminalSessions.shared.end(tabId: id)
        }
    }

    private func addTerminalTab(_ session: TerminalTabSession) {
        TerminalSessions.shared.register(session)
        tabManager.addTerminalTab(id: session.tabId, title: session.title)
        let tabId = session.tabId
        session.onTitleChange = { [weak self] title in
            self?.tabManager.setTerminalTitle(title, forTab: tabId)
        }
    }

    private func presentTerminalFailure(_ failure: TerminalLaunchFailure, client: TerminalCLIRegistry.Client?) {
        guard let presentation = failure.presentation(for: client) else { return }
        let connection = connection
        AlertHelper.showError(presentation, window: contentWindow) { [weak self] action in
            switch action {
            case .retry:
                if client == nil {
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
