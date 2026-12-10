//
//  ConnectionPaneActivity.swift
//  TablePro
//

import AppKit
import Combine
import os

// Work the unavailable pane runs in place before the connect: a driver install or a browser sign-in, with Cancel.
@MainActor
internal final class ConnectionPaneActivity: ObservableObject {
    internal enum Work: Equatable {
        case installingDriver(driverName: String, display: PluginInstallDisplay)
        case signingIn(ConnectionSignInKind)
    }

    internal enum Outcome {
        case finished
        case cancelled
        case failed(Error)
    }

    nonisolated private static let logger = Logger(subsystem: "com.TablePro", category: "ConnectionPaneActivity")

    @Published internal private(set) var work: Work?
    @Published internal private(set) var downloadSize: Int64?

    private var task: Task<Void, Never>?
    private var install: PluginInstallRun?
    private var followed: AnyCancellable?
    private var sizedType: DatabaseType?

    internal var canCancel: Bool {
        switch work {
        case .installingDriver(_, let display): return display.canCancel
        case .signingIn: return true
        case nil: return false
        }
    }

    internal func loadDownloadSize(for type: DatabaseType, manager: PluginManager = .shared) {
        guard sizedType != type else { return }
        sizedType = type
        downloadSize = nil
        Task { [weak self] in
            let size = await manager.driverDownloadSize(for: type)
            guard self?.sizedType == type else { return }
            self?.downloadSize = size
        }
    }

    internal func installDriver(
        for type: DatabaseType,
        driverName: String,
        onEnd: @escaping @MainActor (Outcome) -> Void
    ) {
        guard work == nil else { return }
        let run = PluginInstallRun(pluginName: driverName)
        install = run
        work = .installingDriver(driverName: driverName, display: run.display)
        followed = run.$display.sink { [weak self] display in
            guard case .installingDriver = self?.work else { return }
            self?.work = .installingDriver(driverName: driverName, display: display)
        }
        task = Task { [weak self] in
            let outcome: Outcome
            do {
                try await run.run { onBegin in
                    try await PluginManager.shared.installMissingPlugin(for: type, onBegin: onBegin)
                }
                Self.logger.info("Installed the \(driverName, privacy: .public) driver from the connection window")
                outcome = .finished
            } catch is CancellationError {
                outcome = .cancelled
            } catch {
                Self.logger.error("Driver install failed: \(error.publicLogShape, privacy: .public)")
                outcome = .failed(error)
            }
            self?.end()
            onEnd(outcome)
        }
    }

    internal func signIn(
        _ provider: ConnectionSignInProvider,
        error: Error,
        fields: [String: String],
        window: NSWindow?,
        onEnd: @escaping @MainActor (Outcome) -> Void
    ) {
        guard work == nil else { return }
        work = .signingIn(provider.kind)
        task = Task { [weak self] in
            let outcome: Outcome
            do {
                try await provider.signIn(error, fields, window)
                outcome = Task.isCancelled ? .cancelled : .finished
            } catch {
                outcome = ConnectionFailureClassifier.isUserCancelled(error) ? .cancelled : .failed(error)
            }
            self?.end()
            onEnd(outcome)
        }
    }

    internal func cancel() {
        guard canCancel else { return }
        if let install {
            install.cancel()
        } else {
            task?.cancel()
        }
    }

    private func end() {
        followed = nil
        install = nil
        task = nil
        work = nil
    }

    // The registry lists releases without a size, so the download's own headers give it.
    internal static func progressText(
        driverName: String,
        display: PluginInstallDisplay,
        downloadSize: Int64?
    ) -> String {
        guard display.canCancel else {
            return String(format: String(localized: "Installing the %@ driver…"), driverName)
        }
        guard let fraction = display.fraction, let downloadSize, downloadSize > 0 else {
            return String(format: String(localized: "Downloading the %@ driver…"), driverName)
        }
        let received = Int64((min(max(fraction, 0), 1) * Double(downloadSize)).rounded())
        return String(
            format: String(localized: "Downloading the %1$@ driver (%2$@ of %3$@)"),
            driverName,
            ByteCountFormatter.string(fromByteCount: received, countStyle: .file),
            ByteCountFormatter.string(fromByteCount: downloadSize, countStyle: .file)
        )
    }

    internal static func sizeLine(_ downloadSize: Int64?) -> String? {
        guard let downloadSize, downloadSize > 0 else { return nil }
        return String(
            format: String(localized: "Download size: %@"),
            ByteCountFormatter.string(fromByteCount: downloadSize, countStyle: .file)
        )
    }
}
