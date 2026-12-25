//
//  RoutineDebugChooserSheet.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// Debug > Debug Routine…: every unit the driver can debug in the browsed schema, packages included where the engine has them.
internal struct RoutineDebugChooserSheet: View {
    private enum LoadState {
        case loading
        case failed(String)
        case loaded([Row])
    }

    private struct Row: Identifiable {
        let target: PluginDebugTarget
        var id: String { target.identity }
    }

    let load: @MainActor () async throws -> [PluginDebugTarget]
    let onFinish: @MainActor (PluginDebugTarget?) -> Void

    @State private var loadState: LoadState = .loading
    @State private var searchText = ""
    @State private var selection: Row.ID?

    static func present(
        on coordinator: MainContentCoordinator,
        setup: RoutineDebugSetup,
        load: @escaping @MainActor () async throws -> [PluginDebugTarget]
    ) async -> PluginDebugTarget? {
        await RoutineDebugSheet.present(on: coordinator, setup: setup) { finish in
            RoutineDebugChooserSheet(load: load, onFinish: finish)
        }
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Debug Routine"),
            lead: String(localized: "Routines in this schema the debugger can step through."),
            primary: DialogAction(
                String(localized: "Debug…"),
                isEnabled: selection != nil,
                identifier: "routine-debug-chooser-debug"
            ) {
                if let selection { choose(selection) }
            },
            cancel: DialogAction(String(localized: "Cancel")) { onFinish(nil) }
        ) {
            VStack(spacing: 8) {
                NativeSearchField(
                    text: $searchText,
                    placeholder: String(localized: "Search"),
                    accessibilityIdentifier: "routine-debug-chooser-search"
                )
                content
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .fittedSheet(minWidth: 480, idealWidth: 600, minHeight: 360, idealHeight: 440)
        .task { await reload() }
    }

    @ViewBuilder
    private var content: some View {
        switch loadState {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Listing routines…"))))
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't List the Routines"),
                message: message,
                primary: PaneAction(String(localized: "Try Again"), identifier: "routine-debug-chooser-retry") {
                    Task { await reload() }
                }
            )))
        case .loaded(let rows) where rows.isEmpty:
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "Nothing to Debug"),
                message: String(localized: "This schema has no routine the debugger can step through, such as a PL/pgSQL function or procedure."),
                systemImage: "ladybug"
            )))
        case .loaded:
            if filteredRows.isEmpty {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Matches"),
                    message: String(format: String(localized: "No routine matches \u{201C}%@\u{201D}."), searchText),
                    systemImage: "magnifyingglass",
                    primary: PaneAction(String(localized: "Show All Routines"), identifier: "routine-debug-chooser-show-all") {
                        searchText = ""
                    }
                )))
            } else {
                Table(filteredRows, selection: $selection) {
                    TableColumn(String(localized: "Name")) { row in
                        Text(row.target.name)
                            .help(row.target.name)
                    }
                    TableColumn(String(localized: "Kind")) { row in
                        Text(row.target.kindDisplayName)
                    }
                    .width(min: 80, ideal: 120, max: 200)
                }
                .accessibilityLabel(String(localized: "Routines"))
                .contextMenu(forSelectionType: Row.ID.self) { _ in
                    EmptyView()
                } primaryAction: { identities in
                    if let identity = identities.first { choose(identity) }
                }
            }
        }
    }

    private var filteredRows: [Row] {
        guard case .loaded(let rows) = loadState else { return [] }
        let query = searchText.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return rows }
        return rows.filter { $0.target.name.localizedCaseInsensitiveContains(query) }
    }

    private func choose(_ identity: Row.ID) {
        guard let row = filteredRows.first(where: { $0.id == identity }) else { return }
        onFinish(row.target)
    }

    private func reload() async {
        loadState = .loading
        do {
            let targets = try await load()
            loadState = .loaded(
                targets
                    .sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
                    .map(Row.init(target:))
            )
        } catch {
            loadState = .failed(RoutineDebugController.message(for: error))
        }
    }
}
