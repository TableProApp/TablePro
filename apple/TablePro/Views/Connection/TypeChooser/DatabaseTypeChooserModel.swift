//
//  DatabaseTypeChooserModel.swift
//  TablePro
//

import AppKit
import Combine
import Foundation

@MainActor
final class DatabaseTypeChooserModel: ObservableObject {
    @Published var searchText: String = "" {
        didSet {
            guard searchText != oldValue else { return }
            detectedURL = ConnectionURLDetection.detect(in: searchText)
            searchHoldsDetectedURL = detectedURL != nil
            settleHighlight()
        }
    }

    @Published var highlightedType: DatabaseType? {
        didSet {
            if pendingContinue != nil, pendingContinue != highlightedType {
                pendingContinue = nil
            }
        }
    }

    @Published private(set) var detectedURL: ParsedConnectionURL?
    @Published private(set) var installs: [DatabaseType: PluginInstallRun] = [:]
    @Published private(set) var pendingContinue: DatabaseType?
    // Weak: the window's content holds this model, so a strong reference would keep both alive after the sheet ends.
    weak var hostWindow: NSWindow?
    private var searchHoldsDetectedURL = false

    let catalog: ConnectionEngineCatalog

    init(catalog: ConnectionEngineCatalog) {
        self.catalog = catalog
    }

    convenience init(types: [DatabaseType]? = nil) {
        let types = types ?? PluginManager.shared.allAvailableDatabaseTypes
        self.init(catalog: ConnectionEngineCatalog(engines: types.map { type in
            ConnectionEngine(type: type, needsInstall: DatabaseTypeInstallCheck.requirement(for: type) == .install)
        }))
    }

    func preselect(_ type: DatabaseType?) {
        highlightedType = type
    }

    // A URL in the search field narrows the list to its engine, which Continue then takes without the URL.
    var groups: [ConnectionEngineCatalog.Group] {
        if let detectedURL, searchHoldsDetectedURL {
            guard let engine = catalog.engine(for: detectedURL.type) else { return [] }
            return [ConnectionEngineCatalog.Group(section: ConnectionEngineSection(engine), engines: [engine])]
        }
        return catalog.groups(matching: searchText)
    }

    // Arrowing follows the rows as drawn.
    var orderedTypes: [DatabaseType] {
        groups.flatMap(\.engines).map(\.type)
    }

    var bestMatch: DatabaseType? {
        if let detectedURL, searchHoldsDetectedURL {
            return catalog.engine(for: detectedURL.type)?.type
        }
        return catalog.bestMatch(for: searchText)
    }

    var detectedEngineName: String? {
        detectedURL.map { catalog.name(for: $0.type) }
    }

    func moveHighlight(by offset: Int) {
        let items = orderedTypes
        guard !items.isEmpty else { return }
        guard let current = highlightedType, let index = items.firstIndex(of: current) else {
            highlightedType = offset > 0 ? items.first : items.last
            return
        }
        let target = index + offset
        guard items.indices.contains(target) else { return }
        highlightedType = items[target]
    }

    // A paste outside the search field leaves the query alone and selects the URL's engine.
    @discardableResult
    func receivePaste(_ text: String) -> Bool {
        guard let parsed = ConnectionURLDetection.detect(in: text) else { return false }
        // An earlier URL query would leave the list narrowed to the engine this paste replaces.
        if searchHoldsDetectedURL {
            searchText = ""
        }
        detectedURL = parsed
        searchHoldsDetectedURL = false
        if orderedTypes.contains(parsed.type) {
            highlightedType = parsed.type
        }
        return true
    }

    func dismissDetectedURL() {
        if searchHoldsDetectedURL {
            searchText = ""
        }
        detectedURL = nil
        searchHoldsDetectedURL = false
    }

    // Each query arms its best match, so typing on past a prefix PGlite matched lands on PostgreSQL. Without one the
    // highlight stays while it is still on screen, and a detail-only query arms nothing.
    private func settleHighlight() {
        if let best = bestMatch {
            highlightedType = best
            return
        }
        if let current = highlightedType, orderedTypes.contains(current) { return }
        highlightedType = nil
    }

    func needsInstall(_ type: DatabaseType) -> Bool {
        DatabaseTypeInstallCheck.requirement(for: type) == .install
    }

    func continueAfterInstall(_ type: DatabaseType) {
        pendingContinue = type
    }

    func dropPendingContinue() {
        pendingContinue = nil
    }

    // True once when the install that just finished is the one Continue waits on.
    func takePendingContinue(for type: DatabaseType) -> Bool {
        guard pendingContinue == type, highlightedType == type else { return false }
        pendingContinue = nil
        return true
    }

    // False when the install failed, was cancelled, or another run for the type is already going.
    func install(_ type: DatabaseType) async -> Bool {
        guard installs[type] == nil else { return false }
        let run = PluginInstallRun(pluginName: catalog.name(for: type))
        installs[type] = run
        await PluginManager.shared.waitForInitialLoad()
        guard needsInstall(type) else {
            installs[type] = nil
            return true
        }
        let installed = await PluginInstallPrompt.run(run, window: hostWindow, onEnd: { installs[type] = nil }) { onBegin in
            try await PluginManager.shared.installMissingPlugin(for: type, onBegin: onBegin)
        }
        if !installed, pendingContinue == type {
            pendingContinue = nil
        }
        return installed
    }
}

// Whether the engine step installs a driver before it moves on.
@MainActor
internal enum DatabaseTypeInstallCheck {
    internal enum Requirement: Equatable, Sendable {
        case ready
        case install
    }

    // A bundled driver that did not load is disabled or damaged: no download fixes it, the connect says which.
    nonisolated internal static func requirement(isInstalled: Bool, isDownloadable: Bool) -> Requirement {
        !isInstalled && isDownloadable ? .install : .ready
    }

    internal static func requirement(for type: DatabaseType) -> Requirement {
        requirement(
            isInstalled: PluginManager.shared.isDriverInstalled(for: type),
            isDownloadable: type.isDownloadablePlugin
        )
    }
}
