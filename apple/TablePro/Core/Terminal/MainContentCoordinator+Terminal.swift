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
              let session = services.databaseManager.session(for: connectionId), session.isConnected,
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
        let window = contentWindow
        let size = TerminalLaunch.size(fitting: window?.contentLayoutRect.size, scale: window?.backingScaleFactor ?? 2)
        let appearance = window?.effectiveAppearance ?? NSApp.effectiveAppearance
        Task { [weak self] in
            do {
                let (core, wake) = try await TerminalLaunch.openShell(size: size, appearance: appearance)
                guard let self, self.isTerminalAvailable else {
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
        let window = contentWindow
        let size = TerminalLaunch.size(fitting: window?.contentLayoutRect.size, scale: window?.backingScaleFactor ?? 2)
        let appearance = window?.effectiveAppearance ?? NSApp.effectiveAppearance
        let launcher = TerminalCLILauncher(dependencies: .live(gate: executionGate))
        let offered = terminalClientOffer()
        Task { [weak self] in
            do {
                let launch = try await launcher.launch(session: session, size: size, appearance: appearance)
                guard let self, self.isTerminalAvailable else {
                    launch.session.close()
                    launch.trustAnchors?.remove()
                    return
                }
                self.addTerminalTab(TerminalTabSession(
                    tabId: UUID(),
                    kind: .client(launch.client, connectionId: self.connectionId),
                    core: launch.session,
                    wake: launch.wake,
                    trustAnchors: launch.trustAnchors
                ))
            } catch let failure as TerminalLaunchFailure {
                self?.presentTerminalFailure(failure, client: offered)
            } catch {
                self?.presentTerminalFailure(.failed(error.localizedDescription), client: offered)
            }
        }
    }

    // The same program again in the same tab, its checks and Safe Mode included.
    func reopenTerminal(tabId: UUID) {
        guard isTerminalAvailable, let tabSession = TerminalSessions.shared.session(forTab: tabId) else { return }
        let window = contentWindow
        let size = TerminalLaunch.size(fitting: window?.contentLayoutRect.size, scale: window?.backingScaleFactor ?? 2)
        let appearance = window?.effectiveAppearance ?? NSApp.effectiveAppearance
        switch tabSession.kind {
        case .shell:
            Task { [weak self] in
                do {
                    let (core, wake) = try await TerminalLaunch.openShell(size: size, appearance: appearance)
                    tabSession.replace(core: core, wake: wake, trustAnchors: nil)
                } catch {
                    self?.presentTerminalFailure(.failed(error.localizedDescription), client: nil)
                }
            }
        case .client(let client, _):
            guard let session = services.databaseManager.session(for: connectionId) else {
                presentTerminalFailure(.notConnected, client: client)
                return
            }
            let launcher = TerminalCLILauncher(dependencies: .live(gate: executionGate))
            Task { [weak self] in
                do {
                    let launch = try await launcher.launch(session: session, size: size, appearance: appearance)
                    tabSession.replace(core: launch.session, wake: launch.wake, trustAnchors: launch.trustAnchors)
                } catch let failure as TerminalLaunchFailure {
                    self?.presentTerminalFailure(failure, client: client)
                } catch {
                    self?.presentTerminalFailure(.failed(error.localizedDescription), client: client)
                }
            }
        }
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
        session.onTitleChange = { [weak self] title in
            self?.tabManager.setTerminalTitle(title, forTab: session.tabId)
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
