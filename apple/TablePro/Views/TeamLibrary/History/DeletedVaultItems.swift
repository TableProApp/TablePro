//
//  DeletedVaultItems.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProFFI

@MainActor
internal final class DeletedVaultItemsModel: ObservableObject {
    struct Row: Identifiable, Equatable {
        let item: TeamLibraryItemRef
        // Nil when this Mac never had it.
        let name: String?

        var id: String { "\(item.kind)/\(item.id)" }
    }

    @Published private(set) var rows: [Row] = []
    @Published private(set) var hasRead = false
    @Published private(set) var problem: ItemHistoryProblem?
    // Its sign-in ended or the vault is gone.
    @Published private(set) var isOver = false

    let vaultID: String
    private let library: TeamLibrary
    private let vault: TeamLibraryDestination
    private var observer: AnyCancellable?

    init(vaultID: String, library: TeamLibrary = .shared) {
        self.vaultID = vaultID
        self.library = library
        vault = library.destination(vaultID)
        observer = library.$vaultScopes
            .receive(on: DispatchQueue.main)
            .sink { [weak self] _ in
                guard let self, !self.isOver, !self.library.isOpen(self.vault) else { return }
                self.isOver = true
            }
    }

    var vaultName: String {
        library.teamName(of: vaultID).map(TeamLibraryConflictText.name) ?? String(localized: "the vault")
    }

    func target(_ row: Row) -> ItemHistoryTarget {
        ItemHistoryTarget(vault: vault, item: row.item, name: row.name)
    }

    func load() async {
        do {
            rows = Self.rows(try await library.deletedItems(in: vault))
            problem = nil
        } catch {
            problem = ItemHistoryPresentation.problem(error)
        }
        hasRead = true
    }

    // By name, and what this Mac can't name last.
    static func rows(_ items: [DeletedVaultItemInfo]) -> [Row] {
        items.map { Row(item: $0.item, name: ItemHistoryPresentation.name(of: $0.last)) }
            .sorted { left, right in
                switch (left.name, right.name) {
                case let (left?, right?) where left != right: left.localizedStandardCompare(right) == .orderedAscending
                case (.some, nil): true
                case (nil, .some): false
                default: left.id < right.id
                }
            }
    }
}

internal struct DeletedVaultItemsSheet: View {
    @StateObject private var model: DeletedVaultItemsModel
    @State private var selection: String?
    @State private var shown: ItemHistoryTarget?
    @Environment(\.dismiss) private var dismiss

    init(vaultID: String) {
        _model = StateObject(wrappedValue: DeletedVaultItemsModel(vaultID: vaultID))
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Deleted from %@"), model.vaultName),
            lead: String(localized: "Show an item's versions to restore it.")
        ) {
            VStack(alignment: .leading) {
                List(model.rows, selection: $selection) { row in
                    DeletedVaultItemRow(row: row)
                }
                .listStyle(.bordered(alternatesRowBackgrounds: false))
                .contextMenu(forSelectionType: String.self) { ids in
                    if let id = ids.first {
                        Button(String(localized: "Show Versions")) { show(id) }
                    }
                } primaryAction: { ids in
                    ids.first.map(show)
                }
                .accessibilityLabel(Text("Deleted items"))
                .overlay {
                    if model.rows.isEmpty, model.problem == nil {
                        if model.hasRead {
                            Text("Nothing is deleted from this vault.")
                                .foregroundStyle(.secondary)
                        } else {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                }
                if let problem = model.problem {
                    NoticeLabel(problem.text)
                }
            }
        } actions: {
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Show Versions")) { selection.map(show) }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .disabled(selection == nil)
                .accessibilityIdentifier("deleted-items-show-versions")
        }
        .fittedSheet(minWidth: 460, idealWidth: 520, minHeight: 340, idealHeight: 420)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("deleted-items-sheet")
        .task { await model.load() }
        .onChange(of: model.isOver) { isOver in
            guard isOver else { return }
            shown = nil
            dismiss()
        }
        .sheet(item: $shown, onDismiss: { Task { await model.load() } }) { target in
            ItemHistorySheet(target: target)
        }
    }

    private func show(_ id: String) {
        shown = model.rows.first { $0.id == id }.map(model.target)
    }
}

private struct DeletedVaultItemRow: View {
    let row: DeletedVaultItemsModel.Row

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: row.name ?? ItemHistoryPresentation.kindName(row.item.kind))
                Text(verbatim: row.name == nil
                    ? String(localized: "This Mac never had it, so its name isn't known here.")
                    : ItemHistoryPresentation.kindName(row.item.kind))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        } icon: {
            Image(systemName: ItemHistoryPresentation.symbolName(row.item.kind))
                .foregroundStyle(.secondary)
        }
        .accessibilityElement(children: .combine)
    }
}

// On a vault's page, and on the team's card where the team has one vault and so no page of it.
internal struct VaultHistorySection: View {
    @StateObject private var model: VaultHistoryModel
    @State private var showsDeleted = false
    @State private var asksClear = false

    init(vaultID: String) {
        _model = StateObject(wrappedValue: VaultHistoryModel(vaultID: vaultID))
    }

    var body: some View {
        if let access = model.access {
            Section {
                Button(String(localized: "Deleted Items…")) { showsDeleted = true }
                    .accessibilityIdentifier("vault-deleted-items")
                    .sheet(isPresented: $showsDeleted) { DeletedVaultItemsSheet(vaultID: model.vaultID) }
                if access.canClearVault {
                    HStack(spacing: 8) {
                        Button(String(localized: "Clear History…"), role: .destructive) {
                            model.ask()
                            asksClear = true
                        }
                            .disabled(model.isClearing)
                            .accessibilityIdentifier("vault-clear-history")
                        VaultWorkIndicator(isWorking: model.isClearing)
                    }
                    .messageAlert(isPresented: $asksClear) { [model] in
                        .loss(
                            String(format: String(localized: "Clear the History of “%@”?"), model.vaultName),
                            message: ItemHistoryPresentation.clearVaultConsequence(vault: model.vaultName),
                            verb: String(localized: "Clear History")
                        ) {
                            Task { await model.clear() }
                        }
                    }
                }
                if let problem = model.problem {
                    NoticeLabel(problem.text)
                } else if let outcome = model.outcome {
                    NoticeLabel(outcome, severity: .info)
                }
            } header: {
                Text("Version History")
            } footer: {
                FormFooter {
                    Text("The last 10 versions of each item are kept, and deleted items can be restored from them.")
                }
            }
        }
    }
}
