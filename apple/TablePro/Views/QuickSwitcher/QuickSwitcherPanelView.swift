//
//  QuickSwitcherPanelView.swift
//  TablePro
//

import AppKit
import SwiftUI

struct QuickSwitcherPanelView: View {
    let databaseType: DatabaseType
    let openTables: Set<QuickSwitcherOpenTable>
    let browseSchema: String?
    let onSelect: (QuickSwitcherItem, QuickSwitcherCommitIntent) -> Void
    let onDismiss: () -> Void

    @ObservedObject private var viewModel: QuickSwitcherViewModel

    init(
        viewModel: QuickSwitcherViewModel,
        databaseType: DatabaseType,
        openTables: Set<QuickSwitcherOpenTable> = [],
        browseSchema: String? = nil,
        onSelect: @escaping (QuickSwitcherItem, QuickSwitcherCommitIntent) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.databaseType = databaseType
        self.openTables = openTables
        self.browseSchema = browseSchema
        self.onSelect = onSelect
        self.onDismiss = onDismiss
        self.viewModel = viewModel
    }

    var body: some View {
        QuickSwitcherPanelContent(viewModel: viewModel) { item, intent in
            viewModel.recordSelection(item)
            onSelect(item, intent)
            onDismiss()
        }
        .task(id: ObjectIdentifier(viewModel)) {
            await viewModel.loadItems(
                databaseType: databaseType,
                openTables: openTables,
                browseSchema: browseSchema
            )
        }
        .task(id: ModelTaskKey(model: ObjectIdentifier(viewModel), version: viewModel.crossConnectionLoadVersion)) {
            await viewModel.loadCrossConnectionItems()
        }
        .task(id: ModelTaskKey(model: ObjectIdentifier(viewModel), version: viewModel.crossConnectionQueryLoadVersion)) {
            await viewModel.loadCrossConnectionQueryItems()
        }
        .onReceive(AppEvents.shared.queryHistoryDidUpdate) { _ in
            viewModel.invalidateCrossConnectionQueryItems()
        }
        .onReceive(AppEvents.shared.sqlFavoritesDidUpdate) { _ in
            viewModel.invalidateCrossConnectionQueryItems()
        }
    }
}

// The retained panel keeps this view and swaps its model, so each load is keyed by the model as well.
private struct ModelTaskKey<Version: Equatable>: Equatable {
    let model: ObjectIdentifier
    let version: Version
}

// Installed on every update, not only when joining the window: the retained panel swaps in a new model.
private struct PanelKeyCommandInstaller: NSViewRepresentable {
    let handler: (NSEvent) -> Bool

    func makeNSView(context: Context) -> InstallerView {
        InstallerView()
    }

    func updateNSView(_ nsView: InstallerView, context: Context) {
        nsView.handler = handler
        nsView.install()
    }

    final class InstallerView: NSView {
        var handler: ((NSEvent) -> Bool)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            install()
        }

        func install() {
            (window as? QuickSwitcherPanel)?.keyCommandHandler = handler
        }
    }
}

struct QuickSwitcherPanelContent: View {
    @ObservedObject var viewModel: QuickSwitcherViewModel
    let onCommit: (QuickSwitcherItem, QuickSwitcherCommitIntent) -> Void

    var body: some View {
        QuickSwitcherGlassGroup {
            VStack(spacing: 0) {
                inputRow
                scopeBar
                if showsResultSurface {
                    Divider()
                    results
                }
            }
            .frame(width: QuickSwitcherMetrics.width)
            .quickSwitcherSurface(cornerRadius: QuickSwitcherMetrics.cornerRadius)
        }
        .background {
            PanelKeyCommandInstaller(handler: handleKeyCommand)
        }
    }

    // MARK: - State

    private var trimmedQuery: String {
        viewModel.searchText.trimmingCharacters(in: .whitespaces)
    }

    // Before typing the All scope lists only what was opened lately, so with nothing recent it says how to start.
    private var showsResultSurface: Bool {
        !viewModel.flatItems.isEmpty || !trimmedQuery.isEmpty || viewModel.isLoadingResults
            || viewModel.scope == .all
    }

    // MARK: - Input

    private var inputRow: some View {
        HStack(spacing: 10) {
            Image(systemName: "magnifyingglass")
                .font(.title2)
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)

            QuickSwitcherSearchField(
                text: $viewModel.searchText,
                placeholder: String(localized: "Search tables, views, databases, queries…"),
                onMoveUp: { viewModel.moveSelection(by: -1) },
                onMoveDown: { viewModel.moveSelection(by: 1) },
                onSubmit: { openSelectedItem() }
            )
        }
        .padding(.horizontal)
        .padding(.vertical, 12)
    }

    // MARK: - Scopes

    // HIG Search fields: a scope bar filters among clearly defined categories, drawn as a segmented control of text.
    private var scopeBar: some View {
        Picker(String(localized: "Scope"), selection: $viewModel.scope) {
            ForEach(QuickSwitcherScope.allCases) { scope in
                Text(scope.title).tag(scope)
            }
        }
        .pickerStyle(.segmented)
        .labelsHidden()
        .controlSize(.large)
        // The search field keeps first responder for the panel's whole life.
        .focusable(false)
        .accessibilityIdentifier("quick-switcher-scope-picker")
        .padding(.horizontal)
        .padding(.bottom, 12)
    }

    // MARK: - Results

    @ViewBuilder
    private var results: some View {
        if !viewModel.flatItems.isEmpty {
            resultsList
        } else if viewModel.isLoadingResults {
            HStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text("Loading results…").foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 20)
        } else if trimmedQuery.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Recent Items"),
                message: String(localized: "Type to search tables, views, databases and queries."),
                systemImage: "clock"
            )))
            .frame(height: QuickSwitcherMetrics.stateHeight)
        } else {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Results"),
                message: String(format: String(localized: "Nothing matches “%@”."), trimmedQuery),
                systemImage: "magnifyingglass"
            )))
            .frame(height: QuickSwitcherMetrics.stateHeight)
        }
    }

    private var resultsList: some View {
        ChooserList(
            sections: viewModel.groups.map { ChooserSection(id: $0.id, title: $0.header, items: $0.items) },
            selection: Binding(
                get: { viewModel.selectedItemId },
                set: { viewModel.selectedItemId = $0 }
            ),
            accessibilityLabel: String(localized: "Results"),
            search: viewModel.searchGeneration,
            onCommit: { item in onCommit(item, .open) },
            row: itemRow,
            menu: contextMenuActions
        )
        .accessibilityIdentifier("quick-switcher-results")
    }

    private func itemRow(_ item: QuickSwitcherItem) -> some View {
        HStack {
            Label {
                Text(QuickSwitcherRowChrome.highlightedName(item.name, matchedIndices: item.matchedIndices))
                    .lineLimit(1)
                    .truncationMode(.middle)
            } icon: {
                Image(systemName: item.iconName)
                    .symbolRenderingMode(.hierarchical)
            }

            Spacer(minLength: 8)

            if item.isOpenInTab {
                Text(String(localized: "Open"))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            if !item.subtitle.isEmpty {
                Text(item.subtitle)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.head)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel(Text(item.name))
        .accessibilityValue(Text(accessibilityValue(for: item)))
    }

    // The symbol names the kind on screen; VoiceOver reads it with the location.
    private func accessibilityValue(for item: QuickSwitcherItem) -> String {
        var parts = [item.objectKind.displayName]
        if item.isOpenInTab { parts.append(String(localized: "Open")) }
        if !item.subtitle.isEmpty { parts.append(item.subtitle) }
        return parts.joined(separator: ", ")
    }

    // MARK: - Menu

    @ViewBuilder
    private func contextMenuActions(for item: QuickSwitcherItem) -> some View {
        Button(String(localized: "Open")) {
            viewModel.selectedItemId = item.id
            onCommit(item, .open)
        }
        if item.kind == .table || item.kind == .view || item.kind == .systemTable
            || item.kind == .savedQuery || item.kind == .queryHistory {
            Button(String(localized: "Open in New Tab")) {
                viewModel.selectedItemId = item.id
                onCommit(item, .openInNewWindowTab)
            }
        }
        if item.kind == .table || item.kind == .view || item.kind == .systemTable {
            if viewModel.canOpenStructure(item) {
                Button(String(localized: "Open Structure")) {
                    viewModel.selectedItemId = item.id
                    onCommit(item, .openStructure)
                }
            }
        }
        Divider()
        Button(String(localized: "Copy Name")) {
            copyToPasteboard(item.name)
        }
        if item.kind == .savedQuery || item.kind == .queryHistory {
            Button(String(localized: "Copy Query")) {
                copyToPasteboard(item.payload ?? item.name)
            }
        }
    }

    // MARK: - Keyboard

    private func handleKeyCommand(_ event: NSEvent) -> Bool {
        guard let command = QuickSwitcherKeyCommand.resolve(
            characters: event.charactersIgnoringModifiers ?? "",
            modifiers: event.modifierFlags,
            scopeCount: QuickSwitcherScope.allCases.count
        ) else { return false }

        switch command {
        case let .moveSelection(offset):
            viewModel.moveSelection(by: offset)
        case let .selectScope(index):
            viewModel.scope = QuickSwitcherScope.allCases[index]
        case let .commit(intent):
            commitSelection(intent: intent)
        }
        return true
    }

    private func copyToPasteboard(_ value: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(value, forType: .string)
    }

    private func openSelectedItem() {
        commitSelection(intent: QuickSwitcherKeyCommand.commitIntent(for: NSEvent.modifierFlags))
    }

    private func commitSelection(intent: QuickSwitcherCommitIntent) {
        Task { @MainActor in
            await viewModel.flushPendingFilter()
            guard let item = viewModel.selectedItem() else { return }
            onCommit(item, intent)
        }
    }
}

#Preview("Browse tables") {
    let viewModel = QuickSwitcherViewModel(connectionId: UUID())
    viewModel.allItems = [
        QuickSwitcherItem(frecencyKey: "t1", name: "users", kind: .table, subtitle: "", isOpenInTab: true),
        QuickSwitcherItem(frecencyKey: "t2", name: "user_profiles", kind: .table, subtitle: ""),
        QuickSwitcherItem(frecencyKey: "t3", name: "orders", kind: .table, subtitle: ""),
        QuickSwitcherItem(frecencyKey: "v1", name: "active_users", kind: .view, subtitle: "View"),
        QuickSwitcherItem(frecencyKey: "d1", name: "analytics", kind: .database, subtitle: "Database"),
        QuickSwitcherItem(frecencyKey: "f1", name: "Monthly revenue", kind: .savedQuery, subtitle: "rev")
    ]
    viewModel.scope = .tables
    return QuickSwitcherPanelContent(viewModel: viewModel) { _, _ in }
        .padding(40)
        .background(Color.gray.opacity(0.4))
}

#Preview("Empty") {
    let viewModel = QuickSwitcherViewModel(connectionId: UUID())
    return QuickSwitcherPanelContent(viewModel: viewModel) { _, _ in }
        .padding(40)
        .background(Color.gray.opacity(0.4))
}
