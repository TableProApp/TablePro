import AppKit
import Foundation
import os
import TableProUIModels

@MainActor
internal final class LaunchIntentRouter {
    internal static let shared = LaunchIntentRouter()

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "LaunchIntentRouter")

    private init() {}

    internal func route(_ intent: LaunchIntent) async {
        do {
            switch intent {
            case .openConnection,
                 .openTable,
                 .openQuery,
                 .openAssistant,
                 .openDatabaseURL,
                 .openDatabaseFile,
                 .openSQLFile,
                 .reopenClosedTab:
                try await TabRouter.shared.route(intent)

            case .openDataFile(let url):
                Self.logger.debug("LaunchIntentRouter.route(.openDataFile(\(url.lastPathComponent, privacy: .private(mask: .hash))))")
                try await openDataFileDocument(at: url)

            case .importConnection(let bundle):
                WelcomeRouter.shared.routeImport(bundle)

            case .openConnectionShare(let url):
                WelcomeRouter.shared.routeShare(url)

            case .openSharedLink(let token):
                await SharedLinkOpener.shared.open(token: token)

            case .pairIntegration(let request):
                try await MCPPairingService.shared.startPairing(request)

            case .startMCPServer:
                await startMCPServer()

            case .openSettings(let location):
                WindowOpener.shared.openSettings(location)

            case .showAcknowledgements:
                AcknowledgementsWindowController.present()

            case .installPlugin(let url):
                try await installPlugin(url)
            }
        } catch let error where error.isUserCancellation {
            Self.logger.info("Intent cancelled: \(error.publicLogShape, privacy: .public)")
        } catch {
            Self.logger.error("Intent failed: \(error.publicLogShape, privacy: .public)")
            await presentError(error, for: intent)
        }
    }

    private func openDataFileDocument(at url: URL) async throws {
        Self.logger.debug("LaunchIntentRouter.openDataFileDocument - calling NSDocumentController.shared (\(String(describing: Swift.type(of: NSDocumentController.shared)), privacy: .public)).openDocument for \(url.lastPathComponent, privacy: .private(mask: .hash))")
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            NSDocumentController.shared.openDocument(withContentsOf: url, display: true) { document, alreadyOpen, error in
                Self.logger.debug("LaunchIntentRouter.openDataFileDocument completion - document=\(document == nil ? "nil" : "present", privacy: .public) alreadyOpen=\(alreadyOpen, privacy: .public) error=\(error?.publicLogShape ?? "nil", privacy: .public) \(error?.localizedDescription ?? "nil", privacy: .private)")
                if let error {
                    continuation.resume(throwing: error)
                    return
                }
                if document == nil {
                    Self.logger.warning("NSDocumentController returned no document for \(url.lastPathComponent, privacy: .private(mask: .hash))")
                }
                continuation.resume()
            }
        }
    }

    // No alert: the bridge reads the refusal file and tells its client, and an alert would greet every
    // client that tries while MCP is off or broken.
    private func startMCPServer() async {
        let quits = await Self.startMCPServerLeavesNothingToDo(
            manager: MCPServerManager.shared,
            isIdleMachineSession: { AppActivationPolicyController.shared.isIdleMachineSession }
        )
        guard quits else { return }
        // A terminate from inside a main-actor job never lets the quit's reply task run.
        RunLoop.main.perform {
            MainActor.assumeIsolated { NSApp.terminate(nil) }
        }
    }

    // A launch made only to serve MCP has nothing left to do once the server is refused or fails to start.
    internal static func startMCPServerLeavesNothingToDo(
        manager: MCPServerManager,
        isIdleMachineSession: () -> Bool
    ) async -> Bool {
        do {
            try await manager.lazyStart()
        } catch {
            logger.info("start-mcp refused: \(error.publicLogShape, privacy: .public)")
            return isIdleMachineSession()
        }
        guard case .failed = manager.state else { return false }
        logger.error("start-mcp failed: the MCP server did not start")
        return isIdleMachineSession()
    }

    private func installPlugin(_ url: URL) async throws {
        let entry = try await PluginManager.shared.installPlugin(from: url)
        Self.logger.info("Installed plugin '\(entry.name, privacy: .public)' from Finder")
        WindowOpener.shared.openSettings(revealingPlugin: entry.id)
    }

    private func presentRecoverableError(_ error: Error, for intent: LaunchIntent, title: String) -> Bool {
        guard let connectionId = Self.connectionId(for: intent),
              let connection = ConnectionStorage.shared.loadConnections().first(where: { $0.id == connectionId }),
              let action = ConnectionFailureClassifier.recoveryAction(for: error)
        else { return false }
        let info = ConnectionFailureClassifier.info(for: error)
        let presentation = ErrorPresentation(
            title: info.title ?? title,
            message: info.message,
            recoverySuggestion: info.recoverySuggestion,
            details: info.failureReason,
            actions: [RecoveryAction(action)]
        )
        AlertHelper.showError(presentation, window: NSApp.keyWindow) { _ in
            ConnectionRecoveryPerformer.perform(action, for: connection)
        }
        return true
    }

    private static func connectionId(for intent: LaunchIntent) -> UUID? {
        switch intent {
        case .openConnection(let id):
            return id
        case .openTable(let id, _, _, _, _, _):
            return id
        case .openQuery(let id, _):
            return id
        case .reopenClosedTab(let entry):
            return entry.connectionId
        default:
            return nil
        }
    }

    internal static func failedConnectionId(for intent: LaunchIntent, error: Error) -> UUID? {
        connectionId(for: intent) ?? (error as? TabRouterError)?.windowConnectionId
    }

    // A database URL or file that failed before it had a connection has no name to give.
    internal static func connectFailureTitle(
        for intent: LaunchIntent,
        error: Error,
        among connections: [DatabaseConnection]
    ) -> String {
        let connectionId = intent.targetConnectionId ?? failedConnectionId(for: intent, error: error)
        return ConnectionFailureClassifier.alertTitle(
            connectionName: connections.first { $0.id == connectionId }?.name
        )
    }

    private func presentError(_ error: Error, for intent: LaunchIntent) async {
        if let connectionId = Self.failedConnectionId(for: intent, error: error),
           WindowManager.shared.hasOpenWindow(for: connectionId) {
            Self.logger.info(
                "Failure already shown in the connection window connId=\(connectionId, privacy: .public)"
            )
            return
        }

        let title: String
        switch intent {
        case .pairIntegration:
            title = String(localized: "Couldn't Pair")
        case .installPlugin:
            title = String(localized: "Couldn't Install the Plugin")
        case .openConnection, .openTable, .openQuery, .openAssistant, .openDatabaseURL,
             .openDatabaseFile, .reopenClosedTab:
            title = Self.connectFailureTitle(for: intent, error: error, among: ConnectionStorage.shared.loadConnections())
        case .openSQLFile, .openDataFile:
            title = String(localized: "Couldn't Open the File")
        case .importConnection, .openConnectionShare, .openSharedLink, .startMCPServer, .openSettings,
             .showAcknowledgements:
            title = String(localized: "Couldn't Open the Link")
        }
        if presentRecoverableError(error, for: intent, title: title) { return }
        if error is MCPServerStartError {
            AlertHelper.showError(
                ErrorPresentation(title: title, message: error.localizedDescription, actions: [.openMCPSettings]),
                window: NSApp.keyWindow
            ) { RecoveryActionPerformer.perform($0, connection: nil) }
            return
        }
        AlertHelper.showError(
            error,
            title: title,
            window: NSApp.keyWindow
        )
    }
}

extension TabRouterError: Equatable {
    internal static func == (lhs: TabRouterError, rhs: TabRouterError) -> Bool {
        switch (lhs, rhs) {
        case (.userCancelled, .userCancelled): return true
        case (.connectionNotFound(let l), .connectionNotFound(let r)): return l == r
        case (.malformedDatabaseURL(let l), .malformedDatabaseURL(let r)): return l == r
        case (.unsupportedIntent(let l), .unsupportedIntent(let r)): return l == r
        case (.connectFailedInWindow(let l, _), .connectFailedInWindow(let r, _)): return l == r
        default: return false
        }
    }
}
