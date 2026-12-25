import SwiftUI
import TableProPluginKit

struct PrincipalListPane: View {
    @ObservedObject var viewModel: UsersRolesViewModel
    let onDrop: (Set<PluginPrincipalRef>) -> Void

    @State private var sortOrder = [KeyPathComparator(\PrincipalRow.sortName)]

    private var rows: [PrincipalRow] {
        viewModel.principalRows.sorted(using: sortOrder)
    }

    var body: some View {
        VStack(spacing: 0) {
            content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                NativeSearchField(
                    text: $viewModel.principalFilter,
                    placeholder: String(localized: "Filter")
                )
                .accessibilityIdentifier("usersroles-principal-filter")
                .padding(.horizontal, 10)
                .padding(.vertical, 8)
                Divider()
            }
            .paneBarBackground(Color(nsColor: .controlBackgroundColor))
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            ListBar {
                AddRemoveControlGroup(
                    addLabel: String(localized: "New User or Role"),
                    removeLabel: String(localized: "Drop"),
                    canRemove: !viewModel.selectedRefs.isEmpty && viewModel.canStartDrop,
                    addIdentifier: "usersroles-add",
                    removeIdentifier: "usersroles-remove",
                    onAdd: { viewModel.activeSheet = .create },
                    onRemove: { onDrop(viewModel.selectedRefs) }
                )
                ListBarSeparator()
                ListBarMenu(
                    label: String(localized: "Actions"),
                    systemImage: "ellipsis.circle",
                    identifier: "usersroles-actions"
                ) {
                    selectionActions
                }
            }
            .paneBarBackground(Color(nsColor: .controlBackgroundColor))
        }
    }

    @ViewBuilder
    private var content: some View {
        switch viewModel.listState {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Loading Users and Roles…"))))
        case let .failed(error):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Load Users and Roles"),
                message: error,
                primary: PaneAction(String(localized: "Try Again")) { Task { await viewModel.load(forceReload: true) } }
            )))
        case .noMatches:
            UnavailableStateView.search(text: viewModel.principalFilter)
        case .empty:
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "No Users or Roles"),
                message: String(localized: "This server has no users or roles you can manage."),
                systemImage: "person.2",
                primary: PaneAction(String(localized: "New User or Role")) { viewModel.activeSheet = .create }
            )))
        case .loaded:
            table
        }
    }

    private var table: some View {
        principalTable
            .tableStyle(.inset)
            .alternatingRowBackgroundsCompat()
            .accessibilityIdentifier("usersroles-principal-list")
            .contextMenu(forSelectionType: PluginPrincipalRef.self) { refs in
                rowMenu(refs)
            }
            .onChange(of: viewModel.selectedRefs) { refs in
                viewModel.selection = refs.count == 1 ? refs.first : nil
            }
            .task(id: viewModel.selection) {
                guard let selection = viewModel.selection else { return }
                await viewModel.loadGrants(for: selection)
            }
    }

    private var principalTable: some View {
        Table(rows, selection: $viewModel.selectedRefs, sortOrder: $sortOrder) {
            TableColumn(String(localized: "Name"), value: \PrincipalRow.sortName) { row in
                nameCell(row)
            }

            TableColumn(String(localized: "Kind")) { (row: PrincipalRow) in
                kindCell(row)
            }
            .width(min: 44, ideal: 52, max: 64)
        }
        .accessibilityLabel(String(localized: "Users & Roles"))
    }

    @ViewBuilder
    private func kindCell(_ row: PrincipalRow) -> some View {
        if viewModel.capabilities.roleMembership {
            Text(row.kindTitle)
                .foregroundStyle(.secondary)
        }
    }

    private func nameCell(_ row: PrincipalRow) -> some View {
        HStack(spacing: 6) {
            VStack(alignment: .leading, spacing: 1) {
                Label(row.displayName, systemImage: row.symbolName)
                    .strikethrough(row.stage == .dropped)
                    .foregroundStyle(row.stage == .dropped ? .secondary : .primary)
                    .lineLimit(1)
                    .truncationMode(.middle)

                if !row.attributeSummary.isEmpty {
                    Text(row.attributeSummary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }

            Spacer(minLength: 0)
            statusGlyph(row)
        }
    }

    @ViewBuilder
    private func statusGlyph(_ row: PrincipalRow) -> some View {
        if let symbol = row.statusSymbol, let description = row.statusDescription {
            Image(systemName: symbol)
                .foregroundStyle(.secondary)
                .help(description)
                .accessibilityLabel(description)
        }
    }

    @ViewBuilder
    private func rowMenu(_ refs: Set<PluginPrincipalRef>) -> some View {
        if refs.count > 1 {
            Button(String(localized: "Copy Names")) {
                ClipboardService.shared.writeText(Self.names(of: refs, in: rows))
            }
            Divider()
            dropButton(refs)
        } else if let ref = refs.first {
            if viewModel.capabilities.password {
                Button(String(localized: "Change Password…")) {
                    viewModel.activeSheet = .changePassword(ref)
                }
            }
            Button(String(localized: "Copy Privileges From…")) {
                viewModel.activeSheet = .copyPrivileges(ref)
            }
            Button(String(localized: "Copy Name")) {
                ClipboardService.shared.writeText(ref.displayName)
            }
            Divider()
            if viewModel.changeManager.stage(of: ref) == .dropped {
                Button(String(localized: "Undo Staged Drop")) {
                    viewModel.undoStagedDrop(ref)
                }
            }
            dropButton(refs)
        }
    }

    // The row menu's commands for the selected rows, beside + and −, which drops them.
    @ViewBuilder
    private var selectionActions: some View {
        let refs = viewModel.selectedRefs
        let ref = refs.count == 1 ? refs.first : nil
        let names = Self.names(of: refs, in: rows)
        if viewModel.capabilities.password {
            Button(String(localized: "Change Password…")) {
                if let ref { viewModel.activeSheet = .changePassword(ref) }
            }
            .disabled(ref == nil)
        }
        Button(String(localized: "Copy Privileges From…")) {
            if let ref { viewModel.activeSheet = .copyPrivileges(ref) }
        }
        .disabled(ref == nil)
        Button(refs.count > 1 ? String(localized: "Copy Names") : String(localized: "Copy Name")) {
            ClipboardService.shared.writeText(names)
        }
        .disabled(names.isEmpty)
        Divider()
        Button(String(localized: "Undo Staged Drop")) {
            if let ref { viewModel.undoStagedDrop(ref) }
        }
        .disabled(ref.map { viewModel.changeManager.stage(of: $0) != .dropped } ?? true)
    }

    private func dropButton(_ refs: Set<PluginPrincipalRef>) -> some View {
        Button(String(localized: "Drop…"), role: .destructive) {
            onDrop(refs)
        }
    }

    // One a line, in the order the list shows them.
    static func names(of refs: Set<PluginPrincipalRef>, in rows: [PrincipalRow]) -> String {
        rows.filter { refs.contains($0.ref) }
            .map(\.displayName)
            .joined(separator: "\n")
    }
}
