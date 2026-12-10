//
//  ErrorPresentation+Mac.swift
//  TablePro
//

import AppKit
import Foundation
import TableProPluginKit
import TableProUIModels

extension RecoveryAction {
    var title: String {
        switch self {
        case .retry: String(localized: "Try Again")
        case .editConnection: String(localized: "Edit Connection…")
        case .installPlugin: String(localized: "Install Driver")
        case .openPluginSettings: String(localized: "Open Plugin Settings")
        case .openLocalNetworkSettings: String(localized: "Open System Settings")
        case .showInFinder: String(localized: "Show in Finder")
        case .changeSafeMode: String(localized: "Change Safe Mode…")
        case .openMCPSettings: String(localized: "Open MCP Settings")
        }
    }

    init(_ action: ConnectionRecoveryAction) {
        switch action {
        case .installPlugin: self = .installPlugin
        case .openPluginSettings(let pluginId): self = .openPluginSettings(pluginId: pluginId)
        case .editConnection, .editSignIn: self = .editConnection
        case .openLocalNetworkSettings: self = .openLocalNetworkSettings
        // An alert cannot run the browser flow; connecting again lands the question in the window's pane.
        case .signIn: self = .retry
        }
    }
}

// Words a failure from its error type, so a sheet or a pane offers the fix the cause calls for.
enum ErrorPresentationMapper {
    // Nil for a cancel: nothing failed, so nothing is shown.
    static func presentation(
        for error: Error,
        title: String,
        canEditConnection: Bool = true
    ) -> ErrorPresentation? {
        if ConnectionFailureClassifier.isUserCancelled(error) || DatabaseCancellationDiagnosis.isCancellation(error) {
            return nil
        }
        if let driverError = error as? any PluginDriverError {
            return driverFailure(driverError, title: title, canEditConnection: canEditConnection)
        }
        if let databaseError = error as? DatabaseError,
           let presentation = databaseFailure(databaseError, title: title, canEditConnection: canEditConnection) {
            return presentation
        }
        if case ExportError.fileWriteFailed(let path) = error {
            return ErrorPresentation(
                title: title,
                message: error.localizedDescription,
                actions: [.showInFinder(URL(fileURLWithPath: path))]
            )
        }
        return connectionDomainFailure(error, title: title, canEditConnection: canEditConnection)
    }

    private static func driverFailure(
        _ error: any PluginDriverError,
        title: String,
        canEditConnection: Bool
    ) -> ErrorPresentation {
        var details: [String] = []
        if let code = error.pluginErrorCode, code != 0 {
            details.append(String(format: String(localized: "Error code: %@"), String(code)))
        }
        if let state = error.pluginSqlState, !state.isEmpty {
            details.append("SQLSTATE: \(state)")
        }
        if let detail = error.pluginErrorDetail, !detail.isEmpty {
            details.append(detail)
        }
        let fixesInConnection = canEditConnection && ConnectionFailureClassifier.isAuthenticationFailure(error)
        return ErrorPresentation(
            title: title,
            message: error.pluginErrorMessage,
            details: details.isEmpty ? nil : details.joined(separator: "\n"),
            actions: fixesInConnection ? [.editConnection] : []
        )
    }

    private static func databaseFailure(
        _ error: DatabaseError,
        title: String,
        canEditConnection: Bool
    ) -> ErrorPresentation? {
        switch error {
        case .invalidCredentials:
            return ErrorPresentation(
                title: title,
                message: error.localizedDescription,
                actions: canEditConnection ? [.editConnection] : []
            )
        case .fileNotFound(let path):
            let finder = RecoveryAction.showInFinder(URL(fileURLWithPath: path))
            return ErrorPresentation(
                title: title,
                message: error.localizedDescription,
                actions: canEditConnection ? [.editConnection, finder] : [finder]
            )
        case .connectionFailed, .queryFailed, .notConnected, .unsupportedOperation, .writeSpansDatabases,
             .stagedWriteOutsideBrowsedDatabase, .statementContainsNulCharacter:
            return nil
        }
    }

    private static func connectionDomainFailure(
        _ error: Error,
        title: String,
        canEditConnection: Bool
    ) -> ErrorPresentation {
        let info = ConnectionFailureClassifier.info(for: error)
        var actions: [RecoveryAction] = []
        if let action = ConnectionFailureClassifier.recoveryAction(for: error, canEditConnection: canEditConnection) {
            actions.append(RecoveryAction(action))
        } else if error is SSLHandshakeError, canEditConnection {
            actions.append(.editConnection)
        }
        if let url = fileURL(of: error) {
            actions.append(.showInFinder(url))
        }
        let details = [info.failureReason, info.details, rawCode(of: error)]
            .compactMap { $0 }
            .filter { !$0.isEmpty }
        return ErrorPresentation(
            title: info.title ?? title,
            message: info.message,
            recoverySuggestion: info.recoverySuggestion,
            details: details.isEmpty ? nil : details.joined(separator: "\n"),
            actions: actions
        )
    }

    // A Swift error bridges to a made-up domain and code, so only a real Foundation error names one.
    static func rawCode(of error: Error) -> String? {
        guard error is CocoaError || error is URLError || error is POSIXError || type(of: error) is NSError.Type else {
            return nil
        }
        let nsError = error as NSError
        return "\(nsError.domain) \(nsError.code)"
    }

    private static func fileURL(of error: Error) -> URL? {
        let nsError = error as NSError
        guard nsError.domain == NSCocoaErrorDomain,
              (NSFileErrorMinimum ... NSFileErrorMaximum).contains(nsError.code) else { return nil }
        if let url = nsError.userInfo[NSURLErrorKey] as? URL, url.isFileURL {
            return url
        }
        return (nsError.userInfo[NSFilePathErrorKey] as? String).map { URL(fileURLWithPath: $0) }
    }
}

@MainActor
enum RecoveryActionPerformer {
    static func perform(
        _ action: RecoveryAction,
        connection: DatabaseConnection?,
        opener: WindowOpener = .shared,
        retry: (@MainActor () -> Void)? = nil
    ) {
        switch action {
        case .retry:
            retry?()
        case .editConnection:
            guard let connection else { return }
            // A connect refused over its own settings (an SSL mode the driver lacks, an extension) shows as an issue there.
            opener.openConnectionForm(editing: connection.id, facet: .firstIssue)
        case .installPlugin:
            guard let connection else { return }
            // The connection's window asks for the driver in its pane, the one place every route installs from.
            Task { try? await TabRouter.shared.route(.openConnection(connection.id)) }
        case .openPluginSettings(let pluginId):
            opener.openSettings(revealingPlugin: pluginId)
        case .openLocalNetworkSettings:
            ConnectionRecoveryPerformer.openLocalNetworkSettings()
        case .showInFinder(let url):
            reveal(url)
        case .changeSafeMode:
            guard let connection else { return }
            WindowManager.shared.coordinators(for: connection.id).first?.showSafeModeLevels()
        case .openMCPSettings:
            opener.openSettings(SettingsLocation(row: .mcpServer))
        }
    }

    static func reveal(_ url: URL, fileManager: FileManager = .default) {
        switch revealTarget(for: url, exists: { fileManager.fileExists(atPath: $0.path) }) {
        case .select(let file):
            NSWorkspace.shared.activateFileViewerSelecting([file])
        case .open(let folder):
            NSWorkspace.shared.selectFile(nil, inFileViewerRootedAtPath: folder.path)
        case nil:
            return
        }
    }

    enum RevealTarget: Equatable {
        case select(URL)
        case open(URL)
    }

    // A file that is gone is shown by the nearest folder that still holds its place.
    static func revealTarget(for url: URL, exists: (URL) -> Bool) -> RevealTarget? {
        let standardized = url.standardizedFileURL
        if exists(standardized) { return .select(standardized) }
        var folder = standardized.deletingLastPathComponent()
        while folder.path != "/" {
            if exists(folder) { return .open(folder) }
            folder = folder.deletingLastPathComponent()
        }
        return nil
    }
}
