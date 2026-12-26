//
//  ExportModels.swift
//  TablePro
//

import Foundation
import TableProPluginKit

// MARK: - Export Mode

// `scope` is the container the table lives in, since `orders` exists in every schema and database. Nil means the
// current one. The name is kept by its bytes: a server keeps apart two spellings String equates.
struct PreselectedTable: Hashable {
    let name: CatalogName
    let scope: DatabaseContainerRef?
}

// Looked up once per listed object, so a selection of thousands is keyed by name rather than scanned.
struct PreselectedTables: Equatable {
    let scopesByName: [CatalogName: Set<DatabaseContainerRef?>]
    let scopes: Set<DatabaseContainerRef>

    init(_ tables: Set<PreselectedTable>) {
        scopesByName = Dictionary(grouping: tables, by: \.name).mapValues { Set($0.map(\.scope)) }
        scopes = Set(tables.compactMap(\.scope))
    }
}

enum ExportPreselection: Equatable {
    case tables(PreselectedTables)
    case containers([DatabaseContainerRef])

    static func tables(names: Set<CatalogName>, scope: DatabaseContainerRef?) -> ExportPreselection {
        .tables(PreselectedTables(Set(names.map { PreselectedTable(name: $0, scope: scope) })))
    }

    // An engine that groups by database draws no schema rows, and several of those still report a schema per table,
    // so a schema-shaped scope would match nothing there.
    static func scope(
        for ref: DatabaseTreeTableRef,
        grouping: GroupingStrategy,
        browsedSchema: String? = nil
    ) -> DatabaseContainerRef? {
        // A row that names no schema is the browsed one's: its database would cover the copy in every schema.
        if grouping != .byDatabase, let schema = ref.qualifyingSchema ?? browsedSchema?.nilIfEmpty {
            return .schema(database: ref.database, schema: schema)
        }
        guard grouping != .bySchema, grouping != .hierarchicalSchema else { return nil }
        return ref.database.map { .database($0) }
    }

    // Each row keeps its own scope, so `sales.orders` and `audit.orders` stay two tables.
    static func tables(
        fromSidebarSelection refs: Set<DatabaseTreeTableRef>,
        grouping: GroupingStrategy,
        browsedSchema: String? = nil
    ) -> ExportPreselection {
        .tables(PreselectedTables(Set(refs.map { ref in
            PreselectedTable(
                name: CatalogName(ref.table.name),
                scope: scope(for: ref, grouping: grouping, browsedSchema: browsedSchema)
            )
        })))
    }

    // `container` is the listed ref, not its bare name: a database name matched against schema names selected nothing
    // on a schema-grouped engine. `kind` keeps a routine or trigger that shares a table's name out of a table
    // preselection.
    func selects(
        object: String,
        kind: PluginExportObjectKind,
        inContainer container: DatabaseContainerRef,
        isCurrentContainer: Bool
    ) -> Bool {
        switch self {
        case .tables(let tables):
            guard kind == .table || kind == .view || kind == .materializedView || kind == .foreignTable
                || kind == .sequence else {
                return false
            }
            guard let scopes = tables.scopesByName[CatalogName(object)] else { return false }
            // `isCurrentContainer` comes from the engine's default schema name, "" on engines that hang tables off
            // schemas, so only a named scope answers there.
            return scopes.contains(container)
                || scopes.contains(.database(container.database ?? ""))
                || (isCurrentContainer && scopes.contains(nil))
        case .containers(let refs):
            return refs.contains { $0.covers(container) }
        }
    }

    var singleTableName: String? {
        guard case .tables(let tables) = self, tables.scopesByName.count == 1,
              let (name, scopes) = tables.scopesByName.first, scopes.count == 1
        else { return nil }
        return name.text
    }

    // A file-based engine's database is a path: `/path/to/shop.sqlite` exports as `shop.csv`.
    @MainActor
    func defaultFileName(database: String, type: DatabaseType) -> String? {
        if let singleTableName { return singleTableName }
        let name = containerNames.count == 1 ? containerNames[0] : database
        guard !name.isEmpty else { return nil }
        guard PluginManager.shared.connectionMode(for: type) == .fileBased else { return name }
        let stem = (DatabaseEndpoint.label(for: name, type: type) as NSString).deletingPathExtension
        return stem.isEmpty ? name : stem
    }

    func selectsAllObjects(in container: DatabaseContainerRef) -> Bool {
        guard case .containers(let refs) = self else { return false }
        return refs.contains { $0.covers(container) }
    }

    // Only a scoped table preselection limits the containers it reaches.
    func everyScopeCovers(_ container: DatabaseContainerRef) -> Bool {
        tableScopes.allSatisfy { $0.covers(container) }
    }

    // The containers the dialog opens expanded: a ticked row inside a collapsed section reads as nothing selected.
    var tableScopes: Set<DatabaseContainerRef> {
        guard case .tables(let tables) = self else { return [] }
        return tables.scopes
    }

    var containerNames: [String] {
        guard case .containers(let refs) = self else { return [] }
        return refs.map(\.name)
    }

    // The dialog scopes itself to this database, so exporting one other than the active database lists that one.
    var scopedDatabase: String? {
        guard case .containers(let refs) = self, let first = refs.first else { return nil }
        guard refs.allSatisfy({ CatalogName.same($0.database, first.database) }) else { return nil }
        return first.database
    }

    // The dialog can open a second connection to any database on the server, except on an engine whose database lives
    // inside the driver instance: there only the active database has anything to list.
    static func canPreselect(
        containers: [DatabaseContainerRef],
        activeDatabase: String?,
        canReachOtherDatabases: Bool
    ) -> Bool {
        guard let first = containers.first else { return false }
        guard containers.allSatisfy({ CatalogName.same($0.database, first.database) }) else { return false }
        guard !canReachOtherDatabases else { return true }
        return containers.allSatisfy { CatalogName.same($0.database, activeDatabase) }
    }
}

/// Defines the export mode: either exporting database tables or in-memory query results.
enum ExportMode {
    case tables(connection: DatabaseConnection, preselection: ExportPreselection)
    case queryResults(
        connection: DatabaseConnection,
        tableRows: TableRows,
        suggestedFileName: String,
        fillUnloaded: UnloadedValueFill? = nil,
        hasMoreRows: Bool = false
    )
    case streamingQuery(connection: DatabaseConnection, query: String, suggestedFileName: String)
    case dataSource(DataSourceExportRequest)
}

internal extension ExportMode {
    var connection: DatabaseConnection? {
        switch self {
        case .tables(let connection, _),
             .queryResults(let connection, _, _, _, _),
             .streamingQuery(let connection, _, _):
            return connection
        case .dataSource:
            return nil
        }
    }

    var formatDatabaseTypeId: String {
        switch self {
        case .dataSource(let request):
            return request.databaseTypeId
        case .tables(let connection, _),
             .queryResults(let connection, _, _, _, _),
             .streamingQuery(let connection, _, _):
            return connection.type.rawValue
        }
    }

    // A cut result whose statement can't be sent again leaves rows out of the file, so the dialog says so first.
    var partialRowsNotice: String? {
        guard case .queryResults(_, _, _, _, hasMoreRows: true) = self else { return nil }
        return String(localized: "The result has more rows than are loaded. Only the loaded ones are exported.")
    }

    var listsDatabaseObjects: Bool {
        guard case .tables = self else { return false }
        return true
    }

    var suggestedFileName: String? {
        switch self {
        case .tables:
            return nil
        case .queryResults(_, _, let name, _, _), .streamingQuery(_, _, let name):
            return name
        case .dataSource(let request):
            return request.suggestedFileName
        }
    }
}

// MARK: - Export Configuration

@MainActor
struct ExportConfiguration {
    var formatId: String = "csv"
    var fileName: String = "export"

    var fullFileName: String {
        guard let plugin = PluginManager.shared.exportPlugin(forFormat: formatId) else {
            return "\(fileName).\(formatId)"
        }
        return "\(fileName).\(plugin.currentFileExtension)"
    }

    var fileExtension: String {
        guard let plugin = PluginManager.shared.exportPlugin(forFormat: formatId) else {
            return formatId
        }
        return plugin.currentFileExtension
    }
}

// MARK: - Tree View Models

// One export row as profiles and reloads find it again. Each part is compared by its bytes on its own, so no spelling of
// one part can read as another's, and two overloads or two tables' triggers stay apart.
struct ExportObjectKey: Hashable, Sendable {
    let container: CatalogName
    let kind: String
    let name: CatalogName
    let routineKind: String?
    let identity: CatalogName?
    let parentTable: CatalogName?

    init(container: String, kind: String, name: String, routineKind: String?, identity: String?, parentTable: String?) {
        self.container = CatalogName(container)
        self.kind = kind
        self.name = CatalogName(name)
        self.routineKind = routineKind
        self.identity = identity.map { CatalogName($0) }
        self.parentTable = parentTable.map { CatalogName($0) }
    }

    init(container: String, object: ExportObjectItem) {
        self.init(
            container: container,
            kind: object.kind.rawValue,
            name: object.name,
            routineKind: object.routineKind?.rawValue,
            identity: object.identity,
            parentTable: object.parentTable
        )
    }

    var named: ExportObjectKey {
        ExportObjectKey(
            container: container.description, kind: kind, name: name.description,
            routineKind: nil, identity: nil, parentTable: nil
        )
    }

    // A part this key leaves out matches any: a profile saved before those parts were kept names its object by name.
    func admits(_ other: ExportObjectKey) -> Bool {
        guard named == other.named else { return false }
        return (routineKind == nil || routineKind == other.routineKind)
            && (identity == nil || identity == other.identity)
            && (parentTable == nil || parentTable == other.parentTable)
    }
}

/// One selectable thing in the export tree: a table, a view, a routine, a trigger, a type or a
/// principal whose grants are being exported. `optionValues` stays positionally aligned with the
/// format's full `perTableOptionColumns` for every kind, so a column a kind does not support is a
/// blank slot rather than a shifted one.
struct ExportObjectItem: Identifiable, Hashable {
    let id: UUID
    let name: String
    let databaseName: String
    let kind: PluginExportObjectKind

    /// Whatever addresses this exact object again: a routine's argument signature, a principal's
    /// host part. Nil for a kind that a name alone identifies.
    let identity: String?

    /// The table a trigger fires for. Nil for every other kind.
    let parentTable: String?

    // Function or procedure, so the drop names the right statement. Nil for every other kind.
    let routineKind: PluginRoutineKind?

    var isSelected: Bool = false
    var optionValues: [Bool] = []

    /// Which rows and columns of this object to write. Only a kind that carries rows can narrow.
    var rowScope: PluginExportRowScope = .unrestricted

    init(
        id: UUID = UUID(),
        name: String,
        databaseName: String = "",
        kind: PluginExportObjectKind,
        identity: String? = nil,
        parentTable: String? = nil,
        routineKind: PluginRoutineKind? = nil,
        isSelected: Bool = false,
        optionValues: [Bool] = [],
        rowScope: PluginExportRowScope = .unrestricted
    ) {
        self.id = id
        self.name = name
        self.databaseName = databaseName
        self.kind = kind
        self.identity = identity
        self.parentTable = parentTable
        self.routineKind = routineKind
        self.isSelected = isSelected
        self.optionValues = optionValues
        self.rowScope = rowScope
    }

    var qualifiedName: String {
        databaseName.isEmpty ? name : "\(databaseName).\(name)"
    }

    /// What the row shows after the name, so two overloads of one routine and two triggers of one
    /// table are told apart without opening anything.
    var subtitle: String? {
        switch kind {
        case .routine:
            guard let identity, !identity.isEmpty else { return nil }
            return identity
        case .trigger:
            guard let parentTable, !parentTable.isEmpty else { return nil }
            return parentTable
        case .grant:
            guard let identity, !identity.isEmpty else { return nil }
            return "@\(identity)"
        default:
            return nil
        }
    }

    func hash(into hasher: inout Hasher) {
        hasher.combine(id)
    }

    static func == (lhs: ExportObjectItem, rhs: ExportObjectItem) -> Bool {
        lhs.id == rhs.id
    }
}

struct ExportDatabaseItem: Identifiable {
    let id: UUID
    let name: String
    // What the row shows. `name` stays the identity: a file-based engine's is the full path.
    let title: String
    var objects: [ExportObjectItem]
    var isExpanded: Bool = true
    /// Kinds the tree has not read for this container yet. A collapsed schema lists its tables
    /// from one listing and reads the rest when it is expanded or ticked.
    var unloadedKinds: Set<PluginExportObjectKind>
    var isLoadingObjects = false
    /// Set when the container's own checkbox was turned on before its unread kinds arrived, so
    /// they arrive selected like everything else the click reached.
    var selectsLoadedObjects = false
    // Column values set before the unread kinds arrived, by column index; they arrive with them.
    var arrivingOptionValues: [Int: Bool] = [:]

    init(
        id: UUID = UUID(),
        name: String,
        title: String? = nil,
        objects: [ExportObjectItem],
        isExpanded: Bool = true,
        unloadedKinds: Set<PluginExportObjectKind> = []
    ) {
        self.id = id
        self.name = name
        self.title = title ?? name
        self.objects = objects
        self.isExpanded = isExpanded
        self.unloadedKinds = unloadedKinds
    }

    var hasUnloadedObjects: Bool {
        !unloadedKinds.isEmpty
    }

    /// An object that arrives already selected (a restored row) stays so. Any other is selected
    /// only when the container was ticked whole and nothing in it has been unticked since.
    func mergingLoadedObjects(
        _ loaded: [ExportObjectItem],
        writes: (ExportObjectItem) -> Bool = { _ in true }
    ) -> ExportDatabaseItem {
        // An object that writes nothing stays out of a container tick, so it does not count as unticked.
        let selectsArrivals = selectsLoadedObjects && objects.filter(writes).allSatisfy(\.isSelected)
        let incoming = loaded.filter { unloadedKinds.contains($0.kind) }
        // The table listing reported these sequences as tables; one relation, so the sequence replaces it.
        let sequenceNames = Set(incoming.filter { $0.kind == .sequence }.map { CatalogName($0.name) })
        let replaced = objects.filter { $0.kind == .table && sequenceNames.contains(CatalogName($0.name)) }
        let selectedReplacements = Set(replaced.filter(\.isSelected).map { CatalogName($0.name) })
        let arrivals = incoming.map { object -> ExportObjectItem in
            var arrival = object
            arrival.isSelected = object.isSelected || selectsArrivals
                || (object.kind == .sequence && selectedReplacements.contains(CatalogName(object.name)))
            return arrival
        }
        var merged = self
        merged.objects = objects.filter { !($0.kind == .table && sequenceNames.contains(CatalogName($0.name))) } + arrivals
        merged.unloadedKinds = []
        merged.isLoadingObjects = false
        merged.selectsLoadedObjects = false
        merged.arrivingOptionValues = [:]
        return merged
    }

    // Kept values go on after normalizing, which replaces an arrival's empty list with the defaults.
    func mergingLoadedObjects(_ loaded: [ExportObjectItem], layout: ExportOptionLayout) -> ExportDatabaseItem? {
        let merged = mergingLoadedObjects(loaded, writes: layout.writesSomething)
        guard !merged.objects.isEmpty, let normalized = [merged].normalized(for: layout).first else { return nil }
        let arrivals = Set(normalized.objects.map(\.id)).subtracting(objects.map(\.id))
        return normalized.applyingOptionValues(arrivingOptionValues, toObjects: arrivals, layout: layout)
    }

    func applyingOptionValues(
        _ values: [Int: Bool],
        toObjects ids: Set<UUID>,
        layout: ExportOptionLayout
    ) -> ExportDatabaseItem {
        guard !values.isEmpty, !ids.isEmpty else { return self }
        var updated = self
        updated.objects = objects.map { object in
            guard ids.contains(object.id) else { return object }
            return object.settingOptions(values.filter { layout.supports(columnAt: $0.key, kind: object.kind) })
        }
        return updated
    }

    func withID(_ id: UUID) -> ExportDatabaseItem {
        var copy = ExportDatabaseItem(
            id: id,
            name: name,
            title: title,
            objects: objects,
            isExpanded: isExpanded,
            unloadedKinds: unloadedKinds
        )
        copy.isLoadingObjects = isLoadingObjects
        copy.selectsLoadedObjects = selectsLoadedObjects
        copy.arrivingOptionValues = arrivingOptionValues
        return copy
    }

    var selectedCount: Int {
        objects.count(where: \.isSelected)
    }

    var allSelected: Bool {
        !objects.isEmpty && objects.allSatisfy { $0.isSelected }
    }

    var noneSelected: Bool {
        objects.allSatisfy { !$0.isSelected }
    }

    var selectedObjects: [ExportObjectItem] {
        objects.filter { $0.isSelected }
    }

    /// The kinds present, in dump order, which is the order the groups appear in the tree.
    var presentKinds: [PluginExportObjectKind] {
        var seen: Set<PluginExportObjectKind> = []
        return objects
            .map(\.kind)
            .filter { seen.insert($0).inserted }
            .sorted { $0.dumpOrder < $1.dumpOrder }
    }

    func objects(ofKind kind: PluginExportObjectKind) -> [ExportObjectItem] {
        objects.filter { $0.kind == kind }
    }
}

enum ExportKindReconciliation: Equatable {
    case unchanged
    // The kinds left after narrowing, so a wider format later reads again.
    case narrowed(loadedKinds: Set<PluginExportObjectKind>)
    case reload

    static func next(
        loadedKinds: Set<PluginExportObjectKind>,
        wanted: Set<PluginExportObjectKind>
    ) -> ExportKindReconciliation {
        guard !loadedKinds.isEmpty else { return .unchanged }
        guard wanted.isSubset(of: loadedKinds) else { return .reload }
        return wanted == loadedKinds ? .unchanged : .narrowed(loadedKinds: wanted)
    }
}

// Resolved by the dialog so the tree never looks a plugin up itself.
struct ExportOptionLayout {
    let columns: [PluginExportOptionColumn]
    let defaultValues: [Bool]
    // False for a structure-only format, which ignores a row scope.
    let readsRows: Bool
    let supports: (String, PluginExportObjectKind) -> Bool

    static var none: ExportOptionLayout {
        ExportOptionLayout(columns: [], defaultValues: [], readsRows: true) { _, _ in true }
    }

    func supports(columnAt index: Int, kind: PluginExportObjectKind) -> Bool {
        columns.indices.contains(index) && supports(columns[index].id, kind)
    }

    func writesSomething(_ object: ExportObjectItem) -> Bool {
        columns.isEmpty || object.optionValues.contains(true)
    }

    // Unread kinds count with the value they will arrive with.
    func values(
        ofColumn index: Int,
        in objects: [ExportObjectItem],
        unloadedKinds: Set<PluginExportObjectKind> = [],
        arriving: [Int: Bool] = [:]
    ) -> [Bool] {
        guard columns.indices.contains(index) else { return [] }
        let fallback = defaultValues.count == columns.count ? defaultValues[index] : columns[index].defaultValue
        var values = objects
            .filter { supports(columnAt: index, kind: $0.kind) }
            .map { $0.optionValues[safe: index] ?? columns[index].defaultValue }
        if unloadedKinds.contains(where: { supports(columnAt: index, kind: $0) }) {
            values.append(arriving[index] ?? fallback)
        }
        return values
    }
}

extension ExportObjectItem {
    // Never selects. A selected object left with nothing on is deselected: it would export nothing.
    func settingOptions(_ values: [Int: Bool]) -> ExportObjectItem {
        guard values.keys.contains(where: optionValues.indices.contains) else { return self }
        var updated = self
        for (index, value) in values where updated.optionValues.indices.contains(index) {
            updated.optionValues[index] = value
        }
        if !updated.optionValues.contains(true) {
            updated.isSelected = false
        }
        return updated
    }

    func normalized(forOptionColumnCount optionColumnCount: Int, defaultOptionValues: [Bool]) -> ExportObjectItem {
        guard optionColumnCount > 0 else { return self }
        let fallback = defaultOptionValues.count == optionColumnCount
            ? defaultOptionValues
            : Array(repeating: true, count: optionColumnCount)
        var normalizedItem = self
        if normalizedItem.optionValues.count != optionColumnCount {
            normalizedItem.optionValues = fallback
        }
        if normalizedItem.isSelected, !normalizedItem.optionValues.contains(true) {
            normalizedItem.optionValues = fallback
        }
        return normalizedItem
    }

    func maskingUnsupportedOptions(
        columns: [PluginExportOptionColumn],
        supports: (String, PluginExportObjectKind) -> Bool
    ) -> ExportObjectItem {
        var masked = self
        masked.optionValues = ExportOptionMask.masked(optionValues, columns: columns, kind: kind, supports: supports)
        return masked
    }

    func offersRowScope(on databaseType: DatabaseType) -> Bool {
        kind.carriesRows && ExportDataSourceAdapter.canApplyRowScope(on: databaseType)
    }
}

extension [ExportDatabaseItem] {
    /// A reload keeps each container's identity by name, so the tree keeps what the user expanded
    /// and collapsed instead of meeting every row as new.
    func adoptingIdentities(of prior: [ExportDatabaseItem]) -> [ExportDatabaseItem] {
        var priorIDs: [CatalogName: UUID] = [:]
        for item in prior where priorIDs[CatalogName(item.name)] == nil {
            priorIDs[CatalogName(item.name)] = item.id
        }
        return map { item in
            guard let id = priorIDs[CatalogName(item.name)] else { return item }
            return item.withID(id)
        }
    }

    /// An entry whose container has not read its kind yet still counts as present: it is unread,
    /// not gone.
    func presentEntryCount(of profile: ExportProfile) -> Int {
        var unloadedKinds: [CatalogName: Set<PluginExportObjectKind>] = [:]
        for item in self where item.hasUnloadedObjects {
            unloadedKinds[CatalogName(item.name), default: []].formUnion(item.unloadedKinds)
        }
        let unread = profile.entries.count { entry in
            guard let kind = PluginExportObjectKind(rawValue: entry.kind) else { return false }
            return unloadedKinds[CatalogName(entry.container)]?.contains(kind) == true
        }
        return ExportProfileStorage.matchCount(profile, in: self) + unread
    }

    /// Keeps only what a narrower format can write. A container left with nothing loaded and
    /// nothing unread is dropped, the rule the tree is built with.
    func narrowed(to kinds: Set<PluginExportObjectKind>) -> [ExportDatabaseItem] {
        compactMap { database in
            var narrowed = database
            narrowed.objects = database.objects.filter { kinds.contains($0.kind) }
            narrowed.unloadedKinds = database.unloadedKinds.intersection(kinds)
            return narrowed.objects.isEmpty && narrowed.unloadedKinds.isEmpty ? nil : narrowed
        }
    }

    // Masking keeps a routine from carrying a Data flag that would count it as exportable.
    func normalized(for layout: ExportOptionLayout) -> [ExportDatabaseItem] {
        normalizingOptionValues(optionColumnCount: layout.columns.count, defaultOptionValues: layout.defaultValues)
            .maskingUnsupportedOptions(columns: layout.columns, supports: layout.supports)
    }

    // A profile's option values belong to its format, so the tree is reset for that format first.
    func applyingProfile(
        _ profile: ExportProfile,
        layout: ExportOptionLayout,
        databaseType: DatabaseType
    ) -> [ExportDatabaseItem] {
        ExportProfileStorage.apply(profile, to: self)
            .clearingRowScopes(unavailableOn: databaseType)
            .normalized(for: layout)
    }

    func normalizingOptionValues(optionColumnCount: Int, defaultOptionValues: [Bool]) -> [ExportDatabaseItem] {
        map { database in
            var normalizedDatabase = database
            normalizedDatabase.objects = database.objects.map {
                $0.normalized(forOptionColumnCount: optionColumnCount, defaultOptionValues: defaultOptionValues)
            }
            return normalizedDatabase
        }
    }

    func resettingOptionValues(to values: [Bool]) -> [ExportDatabaseItem] {
        map { database in
            var resetDatabase = database
            resetDatabase.arrivingOptionValues = [:]
            resetDatabase.objects = database.objects.map { object in
                var resetObject = object
                resetObject.optionValues = values
                return resetObject
            }
            return resetDatabase
        }
    }

    func maskingUnsupportedOptions(
        columns: [PluginExportOptionColumn],
        supports: @escaping (String, PluginExportObjectKind) -> Bool
    ) -> [ExportDatabaseItem] {
        map { database in
            var maskedDatabase = database
            maskedDatabase.objects = database.objects.map {
                $0.maskingUnsupportedOptions(columns: columns, supports: supports)
            }
            return maskedDatabase
        }
    }

    func settingOption(
        _ index: Int,
        to value: Bool,
        objectIDs ids: Set<UUID>,
        arrivingIn databaseID: UUID? = nil
    ) -> [ExportDatabaseItem] {
        map { database in
            var updated = database
            updated.objects = database.objects.map { object in
                ids.contains(object.id) ? object.settingOptions([index: value]) : object
            }
            if database.id == databaseID {
                updated.arrivingOptionValues[index] = value
            }
            return updated
        }
    }

    func clearingRowScopes(unavailableOn databaseType: DatabaseType) -> [ExportDatabaseItem] {
        map { database in
            var clearedDatabase = database
            clearedDatabase.objects = database.objects.map { object in
                guard !object.offersRowScope(on: databaseType) else { return object }
                var unscoped = object
                unscoped.rowScope = .unrestricted
                return unscoped
            }
            return clearedDatabase
        }
    }
}
