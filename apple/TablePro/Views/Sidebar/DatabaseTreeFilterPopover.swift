import SwiftUI
import TableProUtilities

internal enum SidebarFilterTarget: Equatable {
    case databases
    case schemas(database: String?)
}

struct DatabaseTreeFilterPopover: View {
    let connectionId: UUID
    let target: SidebarFilterTarget
    let onChange: (Set<String>) -> Void

    @ObservedObject private var treeService = DatabaseTreeMetadataService.shared
    @ObservedObject private var schemaService = SchemaService.shared
    @ObservedObject private var sidebarDisplay = SidebarDisplayPreferences.shared
    @State private var selection: Set<String>
    @State private var searchText: String = ""

    private static let width: CGFloat = 300

    init(
        connectionId: UUID,
        target: SidebarFilterTarget,
        selection: Set<String>,
        onChange: @escaping (Set<String>) -> Void
    ) {
        self.connectionId = connectionId
        self.target = target
        self.onChange = onChange
        _selection = State(initialValue: selection)
    }

    private var showsSystemContainers: Bool {
        sidebarDisplay.options.showSystemContainers
    }

    private var databases: [DatabaseMetadata] {
        treeService.databases(for: connectionId)
    }

    private var schemaDatabase: String {
        guard case .schemas(let database) = target else { return "" }
        return database ?? ""
    }

    private var schemas: [String]? {
        SidebarSchemaFilter().schemaList(connectionId: connectionId, database: schemaDatabase)
    }

    private var systemSchemas: Set<String> {
        guard let type = DatabaseManager.shared.session(for: connectionId)?.connection.type else { return [] }
        return Set(PluginManager.shared.systemSchemaNames(for: type))
    }

    private var candidates: [String] {
        switch target {
        case .databases:
            return DatabaseTreeVisibility.filterCandidates(databases, showsSystem: showsSystemContainers).map(\.name)
        case .schemas:
            return DatabaseTreeVisibility.schemaFilterCandidates(
                schemas ?? [], systemSchemas: systemSchemas, showsSystem: showsSystemContainers
            )
        }
    }

    private var matchingCandidates: [String] {
        guard !searchText.isEmpty else { return candidates }
        return candidates.filter { SidebarNameFilter.matches(query: searchText, candidate: $0) }
    }

    var body: some View {
        content
            .padding()
            .frame(width: Self.width)
    }

    @ViewBuilder
    private var content: some View {
        if candidates.isEmpty {
            emptyState
                .frame(maxWidth: .infinity, minHeight: 160)
        } else {
            CheckableObjectList(
                searchText: $searchText,
                searchPrompt: searchPlaceholder,
                listLabel: listLabel,
                items: matchingCandidates.map(FilterName.init),
                isChecked: { checklist.isShown($0.name) },
                setChecked: { item, isOn in
                    if let updated = checklist.setting(item.name, shown: isOn) {
                        commit(updated)
                    }
                },
                allChecked: checklist.allShown(among: matchingCandidates),
                toggleAll: {
                    if let updated = checklist.togglingAll(visible: matchingCandidates) {
                        commit(updated)
                    }
                },
                summary: countLabel,
                identifierPrefix: "tree-filter"
            ) { item in
                Text(item.name)
            }
        }
    }

    private struct FilterName: Identifiable {
        let name: String
        var id: String { name }
    }

    private var checklist: SidebarFilterChecklist {
        SidebarFilterChecklist(candidates: candidates, selection: selection, isFiltering: isFiltering)
    }

    @ViewBuilder
    private var emptyState: some View {
        switch target {
        case .databases:
            UnavailableStateView(
                String(localized: "No Databases"),
                systemImage: "cylinder",
                description: Text(String(localized: "Connect to load the database list."))
            )
        case .schemas:
            UnavailableStateView(
                String(localized: "No Schemas"),
                systemImage: "folder",
                description: Text(String(localized: "Connect to load the schema list."))
            )
        }
    }

    private var searchPlaceholder: String {
        switch target {
        case .databases: return String(localized: "Search databases")
        case .schemas: return String(localized: "Search schemas")
        }
    }

    private var listLabel: String {
        switch target {
        case .databases: return String(localized: "Databases")
        case .schemas: return String(localized: "Schemas")
        }
    }

    private var isFiltering: Bool {
        switch target {
        case .databases:
            return DatabaseTreeVisibility.isFiltering(
                selected: selection, databases: databases, showsSystem: showsSystemContainers
            )
        case .schemas:
            return DatabaseTreeVisibility.isFilteringSchemas(
                selected: selection, schemas: schemas, systemSchemas: systemSchemas, showsSystem: showsSystemContainers
            )
        }
    }

    private var countLabel: String {
        switch target {
        case .databases:
            guard isFiltering else { return String(localized: "Showing all databases") }
            let summary = DatabaseTreeVisibility.summary(
                databases: databases, selected: selection, showsSystem: showsSystemContainers
            )
            return String(format: String(localized: "Showing %1$lld of %2$lld"), summary.shown, summary.total)
        case .schemas:
            guard isFiltering else { return String(localized: "Showing all schemas") }
            let summary = DatabaseTreeVisibility.schemaSummary(
                schemas: schemas ?? [],
                selected: selection,
                systemSchemas: systemSchemas,
                showsSystem: showsSystemContainers
            )
            return String.localizedStringWithFormat(String(localized: "Showing %1$lld of %2$lld schemas"), summary.shown, summary.total)
        }
    }

    private func commit(_ updated: Set<String>) {
        selection = updated
        onChange(updated)
    }
}
