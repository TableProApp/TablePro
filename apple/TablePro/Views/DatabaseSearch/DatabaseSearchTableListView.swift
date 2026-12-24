import SwiftUI

// The Search navigator's Choose Tables popover: every table, ticked to be searched, under a mixed checkbox per schema.
internal struct DatabaseSearchTableListView: View {
    @ObservedObject internal var session: DatabaseSearchSession

    internal var body: some View {
        VStack(spacing: 0) {
            toolbar
            Divider()
            list
                .frame(height: listHeight)
            if session.catalogState == .loaded, !session.targets.isEmpty {
                Divider()
                Text(session.selectionSummary)
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 12)
                    .padding(.vertical, 6)
                    .accessibilityIdentifier("database-search-selection-summary")
            }
        }
    }

    private var toolbar: some View {
        HStack(spacing: 8) {
            NativeSearchField(
                text: $session.tableFilter,
                placeholder: String(localized: "Filter Tables"),
                controlSize: .small,
                accessibilityIdentifier: "database-search-table-filter"
            )
            Spacer(minLength: 8)
            Button(String(localized: "Select All")) { session.selectAllFiltered() }
                .controlSize(.small)
                .disabled(!session.canSelectAllFiltered)
            Button(String(localized: "Deselect All")) { session.deselectAllFiltered() }
                .controlSize(.small)
                .disabled(!session.canDeselectAllFiltered)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    @ViewBuilder
    private var list: some View {
        switch session.catalogState {
        case .idle, .loading:
            VStack(spacing: 8) {
                ProgressView().controlSize(.small)
                Text(String(localized: "Reading the tables…"))
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .failed(let message):
            UnavailableStateView {
                Label(String(localized: "Couldn't Load Tables"), systemImage: "exclamationmark.triangle")
            } description: {
                RevealedTextView(message)
            } actions: {
                Button(String(localized: "Try Again")) { Task { await session.loadTablesIfNeeded() } }
            }
        case .loaded:
            if session.targets.isEmpty {
                UnavailableStateView {
                    Label(String(localized: "No Tables"), systemImage: "tray")
                } description: {
                    Text(String(localized: "This database reports no tables to search."))
                }
            } else {
                tableList
            }
        }
    }

    private var listHeight: CGFloat {
        guard session.catalogState == .loaded, !session.targets.isEmpty else {
            return DatabaseSearchTableListSizing.stateHeight
        }
        return DatabaseSearchTableListSizing.listHeight(
            rows: session.filteredTargets.count,
            schemas: session.showsSchemas ? session.schemaGroups.count : 0
        )
    }

    private var tableList: some View {
        List {
            if session.showsSchemas {
                ForEach(session.schemaGroups) { group in
                    Section {
                        ForEach(group.targets) { target in
                            row(target, title: target.name)
                        }
                    } header: {
                        schemaToggle(group)
                    }
                }
            } else {
                ForEach(session.filteredTargets) { target in
                    row(target, title: target.name)
                }
            }
        }
        .listStyle(.inset)
        .accessibilityLabel(String(localized: "Tables to Search"))
        .accessibilityIdentifier("database-search-tables")
    }

    private func row(_ target: DatabaseSearchTarget, title: String) -> some View {
        Toggle(isOn: selection(for: target)) {
            Text(title)
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .toggleStyle(.checkbox)
    }

    // A mixed checkbox: on when every table of the schema is ticked, dashed when only some are.
    private func schemaToggle(_ group: DatabaseSearchSchemaGroup) -> some View {
        Toggle(sources: group.targets.map(selection(for:)), isOn: \.self) {
            Text(group.schema ?? "")
        }
        .toggleStyle(.checkbox)
    }

    private func selection(for target: DatabaseSearchTarget) -> Binding<Bool> {
        Binding(
            get: { session.isSelected(target) },
            set: { session.setSelected(target, $0) }
        )
    }
}

// As tall as its rows, up to a cap where the list starts to scroll, like the database switcher (HIG Popovers). The
// heights are what an inset `List` gives a checkbox row and a schema header, measured on macOS 27.
internal enum DatabaseSearchTableListSizing {
    internal static let width: CGFloat = 320
    internal static let stateHeight: CGFloat = 220
    // With the filter bar above and the summary below, the whole popover stays within 420 points.
    internal static let maximumListHeight: CGFloat = 350
    private static let rowHeight: CGFloat = 25.5
    private static let headerHeight: CGFloat = 28
    private static let edgeInsets: CGFloat = 20
    private static let spaceBetweenSections: CGFloat = 20

    internal static func listHeight(rows: Int, schemas: Int) -> CGFloat {
        let headers = CGFloat(schemas) * headerHeight + CGFloat(max(schemas - 1, 0)) * spaceBetweenSections
        // A filter that matches nothing keeps the room of two rows, so the popover never closes up to its bars.
        let content = edgeInsets + headers + CGFloat(max(rows, 2)) * rowHeight
        return min(content.rounded(.up), maximumListHeight)
    }
}
