//
//  ObjectSourceTabView.swift
//  TablePro
//
//  Tab showing the source of one stored procedure, function, trigger, user-defined type, view or
//  driver-declared server object.
//

import Combine
import SwiftUI
import TableProPluginKit
import TableProTheme

@MainActor
final class ObjectSourceLoader: ObservableObject {
    enum State {
        case loading
        case loaded(source: String, attributes: [ObjectAttribute])
        case failed(String)
    }

    private struct Fetched: Sendable {
        let source: String
        let attributes: [ObjectAttribute]
    }

    @Published private(set) var state: State = .loading
    // Why the definition on screen is older than the last reload asked for.
    @Published private(set) var reloadFailure: String?
    private var generation = 0

    private let connectionId: UUID
    private let objectRef: DatabaseObjectRef
    private let metadata: any ScopedMetadataProviding

    init(
        connectionId: UUID,
        objectRef: DatabaseObjectRef,
        metadata: any ScopedMetadataProviding = DatabaseManager.shared
    ) {
        self.connectionId = connectionId
        self.objectRef = objectRef
        self.metadata = metadata
    }

    var source: String {
        if case .loaded(let source, _) = state { return source }
        return ""
    }

    var attributes: [ObjectAttribute] {
        if case .loaded(_, let attributes) = state { return attributes }
        return []
    }

    /// A refresh fetches before it commits, so a failed reload leaves the definition the reader is
    /// looking at on screen and says why in `reloadFailure`, rather than replacing it with an error.
    func load(isRefresh: Bool = false) async {
        generation += 1
        let current = generation
        if !isRefresh {
            state = .loading
            reloadFailure = nil
        }
        do {
            let fetched = try await fetch()
            // A later load started while this one ran, as View > Include Owner and Privileges starts one: it wins.
            guard current == generation else { return }
            state = .loaded(source: fetched.source, attributes: fetched.attributes)
            reloadFailure = nil
        } catch is CancellationError {
        } catch {
            guard current == generation else { return }
            guard case .loaded = state, isRefresh else {
                state = .failed(error.localizedDescription)
                return
            }
            reloadFailure = error.localizedDescription
        }
    }

    /// A connection switch re-parents the tab and SwiftUI restarts its `.task`, so an appearance
    /// fetches only while nothing is loaded. A cancelled or failed load is not `.loaded`, so the
    /// next appearance retries it; Reload and Try Again call `load` and always fetch.
    func loadIfNeeded() async {
        if case .loaded = state { return }
        await load()
    }

    // One round trip, with the attributes the listing carried; a type and a server object read theirs fresh.
    private func fetch() async throws -> Fetched {
        let scope = DatabaseScope(
            connectionId: connectionId,
            database: objectRef.database,
            schema: objectRef.isDatabaseScoped ? nil : objectRef.schema
        )
        let includesAccess = TableDDLAccessPreference.isIncluded
        return try await metadata.withMetadataDriver(scope: scope) { [objectRef] driver in
            switch objectRef.kind {
            case .procedure, .function:
                guard let routine = objectRef.routine else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                let source = try await driver.fetchRoutineDDL(routine)
                return Fetched(source: source, attributes: objectRef.attributes)
            case .trigger:
                guard let trigger = objectRef.trigger else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                let source = try await driver.fetchTriggerDDL(trigger)
                return Fetched(source: source, attributes: objectRef.attributes)
            case .userType:
                guard let type = objectRef.userType else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                let fetched = try await driver.fetchUserDefinedType(type)
                guard let source = fetched.definition, !source.isEmpty else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                return Fetched(source: source, attributes: fetched.attributes)
            case .serverObject:
                guard let object = objectRef.serverObject else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                let fetched = try await driver.fetchServerObject(object)
                guard let source = fetched.definition, !source.isEmpty else {
                    throw PluginObjectSourceError.unsupported(objectRef.name)
                }
                return Fetched(source: source, attributes: fetched.attributes.isEmpty ? objectRef.attributes : fetched.attributes)
            case .view, .materializedView:
                let source = try await TableDDLComposer.fetchDDL(
                    for: objectRef.name,
                    using: driver,
                    includesDependencies: true,
                    includesAccess: includesAccess,
                    schema: objectRef.schema
                )
                return Fetched(source: source, attributes: objectRef.attributes)
            }
        }
    }
}

// The definition fills the tab with no bar of its own (CC-8): its facts are in the inspector, Copy is Edit > Copy,
// export is File > Save As, editing starts with File > Open in New Query Tab, and View > Refresh reloads it.
struct ObjectSourceTabView: View {
    let tabId: UUID
    let databaseType: DatabaseType
    let objectRef: DatabaseObjectRef
    let coordinator: MainContentCoordinator?

    @StateObject private var loader: ObjectSourceLoader

    init(
        tabId: UUID,
        connectionId: UUID,
        databaseType: DatabaseType,
        objectRef: DatabaseObjectRef,
        coordinator: MainContentCoordinator?
    ) {
        self.tabId = tabId
        self.databaseType = databaseType
        self.objectRef = objectRef
        self.coordinator = coordinator
        _loader = StateObject(wrappedValue: ObjectSourceLoader(connectionId: connectionId, objectRef: objectRef))
    }

    var body: some View {
        content
            .task { await loader.loadIfNeeded() }
            .onReceive(AppEvents.shared.tabRefreshRequested) { requestedTabId in
                guard requestedTabId == tabId else { return }
                Task { await loader.load(isRefresh: true) }
            }
            .onReceive(TableDDLAccessPreference.changed) { _ in
                guard objectRef.kind == .view || objectRef.kind == .materializedView else { return }
                Task { await loader.load(isRefresh: true) }
            }
            .onChange(of: loader.attributes) { attributes in
                coordinator?.objectInspectors[tabId]?.adopt(attributes: attributes)
            }
            .showsCode(shownCode)
    }

    private var shownCode: ShownCode? {
        guard !loader.source.isEmpty else { return nil }
        return ShownCode(
            text: loader.source,
            fileName: objectRef.suggestedFileName,
            queryTabTitle: objectRef.displayIdentity,
            database: objectRef.database,
            schema: objectRef.isDatabaseScoped ? nil : objectRef.schema
        )
    }

    @ViewBuilder
    private var content: some View {
        switch loader.state {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the Definition…"))))
                .themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor))
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Definition"),
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "object-source-retry") {
                    Task { await loader.load() }
                }
            )))
            .themeBackground(.editorBackground, native: Color(nsColor: .textBackgroundColor))
        case .loaded:
            VStack(spacing: 0) {
                if let reason = loader.reloadFailure {
                    DefinitionReloadNotice(reason: reason) {
                        Task { await loader.load(isRefresh: true) }
                    }
                }
                CodeViewer(
                    loader.source,
                    databaseType: databaseType,
                    layout: .source,
                    accessibilityIdentifier: "object-source-code"
                )
            }
        }
    }
}
