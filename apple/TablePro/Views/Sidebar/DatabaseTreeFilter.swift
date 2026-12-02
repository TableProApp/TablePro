//
//  DatabaseTreeFilter.swift
//  TablePro
//

import Foundation
import TableProPluginKit
import TableProUtilities

// Names compare by bytes: two schemas Swift's String equates are two containers.
struct DatabaseTreeContainerKey: Hashable {
    let database: String
    let schema: String?
    let searchText: String

    static func == (lhs: Self, rhs: Self) -> Bool {
        CatalogName.same(lhs.database, rhs.database) && CatalogName.same(lhs.schema, rhs.schema)
            && lhs.searchText == rhs.searchText
    }

    func hash(into hasher: inout Hasher) {
        CatalogName.hash(database, into: &hasher)
        CatalogName.hash(schema, into: &hasher)
        hasher.combine(searchText)
    }
}

struct DatabaseTreeContainerSlot: Hashable {
    let database: String
    let schema: String?

    static func == (lhs: Self, rhs: Self) -> Bool {
        CatalogName.same(lhs.database, rhs.database) && CatalogName.same(lhs.schema, rhs.schema)
    }

    func hash(into hasher: inout Hasher) {
        CatalogName.hash(database, into: &hasher)
        CatalogName.hash(schema, into: &hasher)
    }
}

// Equal only while both hold the same storage: `TableInfo ==` leaves out the comment and row count a row draws.
struct SameRows<Element>: Equatable {
    let rows: [Element]

    static func == (lhs: SameRows, rhs: SameRows) -> Bool {
        guard lhs.rows.count == rhs.rows.count else { return false }
        guard !lhs.rows.isEmpty else { return true }
        return lhs.rows.withUnsafeBufferPointer { left in
            rhs.rows.withUnsafeBufferPointer { right in left.baseAddress == right.baseAddress }
        }
    }
}

// Everything one container's filter pass reads: a pass whose inputs have not moved is not run again.
struct DatabaseTreeBucketSource: Equatable {
    let tables: SameRows<TableInfo>
    let routines: SameRows<RoutineInfo>
    let triggers: SameRows<TriggerInfo>
    let userTypes: SameRows<UserDefinedTypeInfo>
    let serverObjects: [String: SameRows<ServerObjectInfo>]
    let searchText: String
    let database: String?

    init(
        tables: [TableInfo],
        routines: [RoutineInfo],
        triggers: [TriggerInfo],
        userTypes: [UserDefinedTypeInfo],
        serverObjects: [String: [ServerObjectInfo]] = [:],
        searchText: String,
        database: String?
    ) {
        self.tables = SameRows(rows: tables)
        self.routines = SameRows(rows: routines)
        self.triggers = SameRows(rows: triggers)
        self.userTypes = SameRows(rows: userTypes)
        self.serverObjects = serverObjects.mapValues { SameRows(rows: $0) }
        self.searchText = searchText
        self.database = database
    }

    func filtered() -> DatabaseTreeObjectBuckets {
        DatabaseTreeFilter.objectBuckets(
            tables: tables.rows,
            routines: routines.rows,
            triggers: triggers.rows,
            userTypes: userTypes.rows,
            serverObjects: serverObjects.mapValues(\.rows),
            searchText: searchText,
            database: database
        )
    }
}

// Kept across reloads; `dropUnused()` lets go of containers nobody asked for since the last call.
struct DatabaseTreeBucketMemo<Key: Hashable> {
    private var entries: [Key: (source: DatabaseTreeBucketSource, buckets: DatabaseTreeObjectBuckets)] = [:]
    private var used: Set<Key> = []

    mutating func buckets(for key: Key, source: DatabaseTreeBucketSource) -> DatabaseTreeObjectBuckets {
        used.insert(key)
        if let entry = entries[key], entry.source == source { return entry.buckets }
        let buckets = source.filtered()
        entries[key] = (source, buckets)
        return buckets
    }

    mutating func dropUnused() {
        entries = entries.filter { used.contains($0.key) }
        used.removeAll()
    }
}

// One filtered pass per container, read by the container row and every group under it.
struct DatabaseTreeObjectBuckets {
    let tables: [SidebarObjectKind: [TableInfo]]
    let routines: [SidebarObjectKind: [RoutineInfo]]
    let triggers: [TriggerInfo]
    let userTypes: [UserDefinedTypeInfo]
    // Keyed by the declared kind's id.
    let serverObjects: [String: [ServerObjectInfo]]

    init(
        tables: [SidebarObjectKind: [TableInfo]],
        routines: [SidebarObjectKind: [RoutineInfo]],
        triggers: [TriggerInfo],
        userTypes: [UserDefinedTypeInfo] = [],
        serverObjects: [String: [ServerObjectInfo]] = [:]
    ) {
        self.tables = tables
        self.routines = routines
        self.triggers = triggers
        self.userTypes = userTypes
        self.serverObjects = serverObjects
    }

    var isEmpty: Bool {
        tables.values.allSatisfy(\.isEmpty)
            && routines.values.allSatisfy(\.isEmpty)
            && triggers.isEmpty
            && userTypes.isEmpty
            && serverObjects.values.allSatisfy(\.isEmpty)
    }

    // A declared kind compares by id, so the key built here finds the declared descriptor.
    var itemCounts: [SidebarObjectKind: Int] {
        var counts = tables.mapValues(\.count)
        for (kind, list) in routines {
            counts[kind, default: 0] += list.count
        }
        counts[.trigger, default: 0] += triggers.count
        if !userTypes.isEmpty {
            counts[.type, default: 0] += userTypes.count
        }
        for (kindId, list) in serverObjects where !list.isEmpty {
            counts[.server(SidebarServerObjectKind(id: kindId)), default: 0] += list.count
        }
        return counts
    }
}

enum DatabaseTreeFilter {
    static func matches(_ query: String, _ candidate: String) -> Bool {
        SidebarNameFilter.matches(query: query, candidate: candidate)
    }

    /// Who opened a row. `search` is the filter opening a schema because the listing found a match in it.
    enum DisclosureOrigin: Equatable {
        case user
        case restore
        case search
    }

    /// A schema the search opened draws its tables from the all-schema listing, which already holds
    /// every row it can match, so opening it reads nothing. Opened by hand or restored, it reads.
    static func readsOnDisclosure(origin: DisclosureOrigin) -> Bool {
        origin != .search
    }

    enum SchemaContentSource: Equatable {
        case loaded
        case listing([TableInfo])
        case pending
        case failed(String)
    }

    /// While searching, the listing answers for a schema whose own tables are unread or overtaken,
    /// and keeps answering while a hand-started read runs, so the matched rows stay put.
    static func schemaContentSource(
        searching: Bool,
        tables: MetadataLoadPhase,
        isTablesCurrent: Bool,
        listingRows: [TableInfo]?
    ) -> SchemaContentSource {
        if searching, let listingRows, !(tables.isLoaded && isTablesCurrent) {
            return .listing(listingRows)
        }
        switch tables {
        case .loaded: return .loaded
        case .failed(let message): return .failed(message)
        case .idle, .loading: return .pending
        }
    }

    /// `database` is where the objects live when the caller knows it. A qualified search matches
    /// each object's own schema, and the database only when the search names one.
    static func filteredTables(_ tables: [TableInfo], searchText: String, database: String? = nil) -> [TableInfo] {
        let matched = SidebarSearch(searchText).ranked(
            tables, name: { $0.name }, comment: { $0.comment }, database: database, schema: { $0.schema }
        )
        return deduplicated(matched, by: TableIdentity.init)
    }

    // The fields `TableInfo.id` is built from, without escaping and joining a string for every row.
    // The id reads an empty schema as none, so the key does too. Names by bytes, as the server keeps them.
    private struct TableIdentity: Hashable {
        let name: CatalogName
        let schema: CatalogName?
        let type: TableInfo.TableType
        let isTemporary: Bool

        init(_ table: TableInfo) {
            name = CatalogName(table.name)
            schema = table.schema?.isEmpty == false ? table.schema.map { CatalogName($0) } : nil
            type = table.type
            isTemporary = table.isTemporary
        }
    }

    static func filteredRoutines(
        _ routines: [RoutineInfo],
        searchText: String,
        database: String? = nil
    ) -> [RoutineInfo] {
        let matched = SidebarSearch(searchText).ranked(routines, name: { $0.name }, database: database, schema: { $0.schema })
        return deduplicated(matched, by: \.id)
    }

    // By name only: a Recent row draws the stored entry, which has no comment to show why it matched.
    static func filteredRecentEntries(
        _ entries: [RecentTableEntry],
        searchText: String,
        database: String?
    ) -> [RecentTableEntry] {
        let search = SidebarSearch(searchText)
        guard !search.isEmpty else { return entries }
        return entries.filter { search.matchesObject(named: $0.name, database: database, schema: $0.schema) }
    }

    /// A trigger is findable by its own name and by the table it fires for, because a reader who
    /// knows only the table is exactly the reader the database-level list exists for.
    static func filteredTriggers(
        _ triggers: [TriggerInfo],
        searchText: String,
        database: String? = nil
    ) -> [TriggerInfo] {
        let search = SidebarSearch(searchText)
        let matched = search.ranked(triggers, name: { $0.name }, database: database, schema: { $0.schema })
        let byTable = search.nameQuery.isEmpty
            ? []
            : triggers.filter { trigger in
                guard let table = trigger.table else { return false }
                return search.matchesObject(named: table, database: database, schema: trigger.schema)
            }
        return deduplicated(matched + byTable, by: \.id)
    }

    static func filteredUserTypes(
        _ types: [UserDefinedTypeInfo],
        searchText: String,
        database: String? = nil
    ) -> [UserDefinedTypeInfo] {
        let matched = SidebarSearch(searchText).ranked(types, name: { $0.name }, database: database, schema: { $0.schema })
        return deduplicated(matched, by: \.id)
    }

    static func filteredServerObjects(
        _ objects: [ServerObjectInfo],
        searchText: String,
        database: String? = nil
    ) -> [ServerObjectInfo] {
        let matched = SidebarSearch(searchText).ranked(objects, name: { $0.name }, database: database, schema: { $0.schema })
        return deduplicated(matched, by: \.id)
    }

    static func objectBuckets(
        tables: [TableInfo],
        routines: [RoutineInfo],
        triggers: [TriggerInfo],
        userTypes: [UserDefinedTypeInfo] = [],
        serverObjects: [String: [ServerObjectInfo]] = [:],
        searchText: String,
        database: String? = nil
    ) -> DatabaseTreeObjectBuckets {
        var tableBuckets: [SidebarObjectKind: [TableInfo]] = [:]
        for table in filteredTables(tables, searchText: searchText, database: database) {
            tableBuckets[SidebarObjectKind.resolve(tableType: table.type), default: []].append(table)
        }
        var routineBuckets: [SidebarObjectKind: [RoutineInfo]] = [:]
        for routine in filteredRoutines(routines, searchText: searchText, database: database) {
            routineBuckets[routine.kind.sidebarObjectKind, default: []].append(routine)
        }
        return DatabaseTreeObjectBuckets(
            tables: tableBuckets,
            routines: routineBuckets,
            triggers: filteredTriggers(triggers, searchText: searchText, database: database),
            userTypes: filteredUserTypes(userTypes, searchText: searchText, database: database),
            serverObjects: serverObjects.mapValues {
                filteredServerObjects($0, searchText: searchText, database: database)
            }
        )
    }

    /// What a hierarchical tree has read of one schema, filtered by the search.
    struct LoadedSchemaContent {
        let buckets: DatabaseTreeObjectBuckets
        /// Every kind has answered. One that failed or is still coming may hold the match.
        let isSettled: Bool
        /// Read since the last catalog change, which may have created or dropped anything in it.
        let isCurrent: Bool
    }

    /// A hierarchical tree lists every schema of the database and judges each one without reading
    /// it. A schema's own lists answer first while they are current. Otherwise the database's
    /// all-schema listing answers for its tables, which is all the listing holds: a procedure,
    /// function, trigger or type is found only in a schema whose objects have been read, and one
    /// read before the last catalog change still counts, since the match expands the schema and the
    /// expansion reads it again. A schema nothing can answer for yet stays on screen, collapsed.
    ///
    /// `database` is the one being browsed, when the engine has one, so a search that names it
    /// (`shop.hr.employees`) can match. `listingCoversSchema` is false for a schema the listing
    /// leaves out on purpose, a system schema.
    static func hierarchicalSchemaSearchVerdict(
        schema: String,
        database: String?,
        searchText: String,
        loadedContent: LoadedSchemaContent?,
        listingMatches: SchemaListingMatches?,
        listingCoversSchema: Bool
    ) -> SchemaSearchVerdict {
        let search = SidebarSearch(searchText)
        if search.matchesContainer(database: database, schema: schema) { return .match }
        if let loadedContent {
            if !loadedContent.buckets.isEmpty { return .match }
            if loadedContent.isSettled, loadedContent.isCurrent { return .noMatch }
        }
        let unanswered: SchemaSearchVerdict = search.admits(database: database, schema: schema) ? .unknown : .noMatch
        let listingAnswers = listingCoversSchema && listingMatches?.answers(for: schema) == true
        if listingAnswers, listingMatches?.matched.contains(CatalogName(schema)) == true { return .match }
        if let loadedContent { return loadedContent.isSettled ? .noMatch : unanswered }
        return listingAnswers || !listingCoversSchema ? .noMatch : unanswered
    }

    @MainActor
    static func hierarchicalLoadedContent(
        in service: SchemaService,
        connectionId: UUID,
        schema: String,
        searchText: String,
        database: String?,
        filter: (DatabaseTreeBucketSource) -> DatabaseTreeObjectBuckets = { $0.filtered() }
    ) -> LoadedSchemaContent? {
        guard service.hasLoadedContent(for: connectionId, schema: schema) else { return nil }
        return LoadedSchemaContent(
            buckets: filter(DatabaseTreeBucketSource(
                tables: service.tables(for: connectionId, schema: schema),
                routines: service.routines(for: connectionId, schema: schema),
                triggers: service.triggers(for: connectionId, schema: schema),
                userTypes: service.userDefinedTypes(for: connectionId, schema: schema),
                serverObjects: service.serverObjectsByKind(for: connectionId, schema: schema),
                searchText: searchText,
                database: database
            )),
            isSettled: service.isSchemaSettled(for: connectionId, schema: schema),
            isCurrent: service.isSchemaCurrent(for: connectionId, schema: schema)
        )
    }

    /// The schemas a held listing answers for, nil when it answers for every schema.
    static func coveredSchemas(_ selection: CatalogTableListing.SchemaSelection?) -> Set<String>? {
        guard case .only(let kept) = selection else { return nil }
        return kept
    }

    // A schema matched by name shows everything inside it, or it would report no items.
    static func hierarchicalBucketSource(
        schema: String,
        tables: [TableInfo],
        routines: [RoutineInfo],
        triggers: [TriggerInfo],
        userTypes: [UserDefinedTypeInfo],
        serverObjects: [String: [ServerObjectInfo]] = [:],
        searchText: String,
        database: String? = nil
    ) -> DatabaseTreeBucketSource {
        let matchesSchema = SidebarSearch(searchText).matchesContainer(database: database, schema: schema)
        return DatabaseTreeBucketSource(
            tables: tables,
            routines: routines,
            triggers: triggers,
            userTypes: userTypes,
            serverObjects: serverObjects,
            searchText: matchesSchema ? "" : searchText,
            database: database
        )
    }

    /// `contentMatches` answers for what is inside a schema, and for a qualified search it has to
    /// apply the search's containers itself, as `schemaSearchVerdict` does.
    static func visibleSchemas(
        _ schemas: [String],
        systemSchemas: Set<String>,
        activeSchema: String?,
        showsSystem: Bool,
        searchText: String,
        database: String? = nil,
        selected: Set<String> = [],
        pinned: Set<String> = [],
        contentMatches: (String) -> Bool
    ) -> [String] {
        let browsable = DatabaseTreeVisibility.visibleSchemas(
            schemas,
            systemSchemas: systemSchemas,
            activeSchema: activeSchema,
            showsSystem: showsSystem,
            selected: selected,
            pinned: pinned
        )
        let search = SidebarSearch(searchText)
        let matched = search.isEmpty
            ? browsable
            : browsable.filter { search.matchesContainer(database: database, schema: $0) || contentMatches($0) }
        return deduplicated(matched, by: { CatalogName($0) })
    }

    /// While searching, a container's kind section opens only when it holds a match. Opening every
    /// section put a "No items" row under each empty kind of each matching container, burying the
    /// match it was opened for. Outside a search the user's own choice stands.
    static func objectGroupIsExpanded(searching: Bool, matchCount: Int, stored: Bool) -> Bool {
        searching ? matchCount > 0 : stored
    }

    /// What a search can say about one schema of a tree. `unknown` is a schema whose objects neither
    /// the tree nor the all-schema listing can answer for yet, which stays on screen collapsed:
    /// reading it as empty would hide it for the whole life of the filter.
    enum SchemaSearchVerdict: Equatable {
        case match
        case noMatch
        case unknown

        var isVisible: Bool {
            self != .noMatch
        }
    }

    /// One pass over a database's all-schema listing, recording which schemas hold a match. A tree
    /// judges hundreds of schemas against the same listing, and scanning it once per schema cost a
    /// comparison per table per schema on every redraw. A schema outside `covered`, the set a filtered
    /// listing was read for, was never asked about, so the listing cannot say it holds no match.
    struct SchemaListingMatches: Equatable {
        let listed: Set<CatalogName>
        let matched: Set<CatalogName>
        let unlisted: Set<String>
        let covered: Set<String>?
        let rowsBySchema: [CatalogName: [TableInfo]]

        init(listing: CatalogTableListing.Result, database: String, searchText: String, covered: Set<String>? = nil) {
            self.init(
                groups: SchemaListingGroups(tables: listing.tables),
                unlisted: listing.unlistedSchemas,
                database: database,
                searchText: searchText,
                covered: covered
            )
        }

        init(groups: SchemaListingGroups, unlisted: Set<String>, database: String, searchText: String, covered: Set<String>?) {
            let search = SidebarSearch(searchText)
            var matched: Set<CatalogName> = []
            for (schema, rows) in groups.rowsBySchema
            where rows.contains(where: {
                search.matchesObject(named: $0.name, comment: $0.comment, database: database, schema: schema.text)
            }) {
                matched.insert(schema)
            }
            self.listed = Set(groups.rowsBySchema.keys)
            self.matched = matched
            self.unlisted = unlisted
            self.covered = covered
            self.rowsBySchema = groups.rowsBySchema
        }

        func answers(for schema: String) -> Bool {
            !unlisted.contains(schema) && covered?.contains(schema) != false
        }
    }

    // A keystroke changes which schemas match, never which rows each schema lists, so the grouping
    // waits for the next listing. Grouping 50,000 rows again on every keystroke copied each of them.
    struct SchemaListingGroups {
        let rowsBySchema: [CatalogName: [TableInfo]]

        init(tables: [TableInfo]) {
            var rowsBySchema: [CatalogName: [TableInfo]] = [:]
            for table in tables {
                guard let schema = table.schema else { continue }
                rowsBySchema[CatalogName(schema), default: []].append(table)
            }
            self.rowsBySchema = rowsBySchema
        }
    }

    // Redraws and body evaluations share one scan per database until the listing, search or coverage moves.
    struct SchemaListingMatchesMemo {
        private struct Entry {
            let tables: SameRows<TableInfo>
            let unlisted: Set<String>
            let searchText: String
            let covered: Set<String>?
            let matches: SchemaListingMatches
        }

        private struct GroupsEntry {
            let tables: SameRows<TableInfo>
            let groups: SchemaListingGroups
        }

        private var entries: [String: Entry] = [:]
        private var groupsEntries: [String: GroupsEntry] = [:]

        mutating func matches(
            listing: CatalogTableListing.Result,
            database: String,
            searchText: String,
            covered: Set<String>?
        ) -> SchemaListingMatches {
            let tables = SameRows(rows: listing.tables)
            if let entry = entries[database], entry.searchText == searchText, entry.covered == covered,
               entry.unlisted == listing.unlistedSchemas, entry.tables == tables {
                return entry.matches
            }
            let groups: SchemaListingGroups
            if let entry = groupsEntries[database], entry.tables == tables {
                groups = entry.groups
            } else {
                groups = SchemaListingGroups(tables: listing.tables)
                groupsEntries[database] = GroupsEntry(tables: tables, groups: groups)
            }
            let matches = SchemaListingMatches(
                groups: groups,
                unlisted: listing.unlistedSchemas,
                database: database,
                searchText: searchText,
                covered: covered
            )
            entries[database] = Entry(
                tables: tables,
                unlisted: listing.unlistedSchemas,
                searchText: searchText,
                covered: covered,
                matches: matches
            )
            return matches
        }

        mutating func removeAll() {
            entries.removeAll()
            groupsEntries.removeAll()
        }
    }

    /// The schema's own loaded lists answer first. A schema the tree has not loaded is judged from
    /// the database's all-schema listing, and is unknown while that listing is missing, failed, or
    /// says it could not read the schema, unless a qualified search names another schema: holding
    /// every schema on screen for an object literally named with a dot is not worth it.
    ///
    /// `listingCoversSchema` is false for a schema the listing leaves out on purpose, a system
    /// schema, which is judged by its loaded lists alone, as every unloaded schema used to be.
    /// `countsSchemaName` is false where a schema that matches only by its own name would be
    /// noise, as in the flat list, which names a schema only for the objects found in it.
    static func schemaSearchVerdict(
        schema: String,
        database: String,
        searchText: String,
        loadedContent: DatabaseTreeObjectBuckets?,
        listingMatches: SchemaListingMatches?,
        listingCoversSchema: Bool = true,
        countsSchemaName: Bool = true
    ) -> SchemaSearchVerdict {
        let search = SidebarSearch(searchText)
        let namesContainer = search.qualified != nil || countsSchemaName
        if namesContainer, search.matchesContainer(database: database, schema: schema) { return .match }
        if let loadedContent { return loadedContent.isEmpty ? .noMatch : .match }
        guard listingCoversSchema else { return .noMatch }
        guard let listingMatches, listingMatches.answers(for: schema) else {
            return search.admits(database: database, schema: schema) ? .unknown : .noMatch
        }
        return listingMatches.matched.contains(CatalogName(schema)) ? .match : .noMatch
    }

    /// A schema's objects as the tree has loaded them, filtered by the search. Nil until its tables
    /// are loaded, so a search can tell a schema holding no match from one nobody has listed yet.
    @MainActor
    static func loadedObjectBuckets(
        in service: DatabaseTreeMetadataService,
        connectionId: UUID,
        database: String,
        schema: String?,
        searchText: String,
        listingMatches: SchemaListingMatches? = nil,
        filter: (DatabaseTreeBucketSource) -> DatabaseTreeObjectBuckets = { $0.filtered() }
    ) -> DatabaseTreeObjectBuckets? {
        guard case .loaded(let loaded) = service.tablesLoadState(
            connectionId: connectionId, database: database, schema: schema
        ) else { return nil }
        var tables = loaded
        // While searching, overtaken tables yield to the listing's, as the tree draws them.
        if !searchText.isEmpty, let schema, let listingMatches, listingMatches.answers(for: schema),
           !service.isTablesCurrent(connectionId: connectionId, database: database, schema: schema) {
            tables = listingMatches.rowsBySchema[CatalogName(schema)] ?? []
        }
        let serverKinds = service.serverKinds(connectionId: connectionId, database: database, schema: schema)
        return filter(DatabaseTreeBucketSource(
            tables: tables,
            routines: service.routines(connectionId: connectionId, database: database, schema: schema),
            triggers: service.triggers(connectionId: connectionId, database: database, schema: schema),
            userTypes: service.userDefinedTypes(connectionId: connectionId, database: database, schema: schema),
            serverObjects: Dictionary(uniqueKeysWithValues: serverKinds.map { kind in
                (kind.id, service.serverObjects(connectionId: connectionId, database: database, schema: schema, kindId: kind.id))
            }),
            searchText: searchText,
            database: database
        ))
    }

    /// The schemas besides the browsed one that a search found objects in, which the flat list adds
    /// below its own sections. Only confirmed matches are named: a flat list that also named every
    /// schema whose listing had not arrived would read as a list of results.
    static func otherSchemaMatches(
        database: String,
        browsedSchema: String?,
        searchText: String,
        hiddenSchemas: Set<String>,
        listingMatches: SchemaListingMatches?,
        keptSchemas: Set<String>? = nil,
        loadedContent: (String, SchemaListingMatches) -> DatabaseTreeObjectBuckets?
    ) -> [String] {
        guard !SidebarSearch(searchText).isEmpty, let listingMatches else { return [] }
        return listingMatches.listed
            .map(\.text)
            .filter { schema in
                guard !CatalogName.same(schema, browsedSchema), !hiddenSchemas.contains(schema) else { return false }
                if let keptSchemas, !keptSchemas.contains(schema) { return false }
                return schemaSearchVerdict(
                    schema: schema,
                    database: database,
                    searchText: searchText,
                    loadedContent: loadedContent(schema, listingMatches),
                    listingMatches: listingMatches,
                    countsSchemaName: false
                ) == .match
            }
            .sorted { $0.localizedStandardCompare($1) == .orderedAscending }
    }

    private static func deduplicated<Element, Key: Hashable>(
        _ items: [Element],
        by key: (Element) -> Key
    ) -> [Element] {
        var seen = Set<Key>()
        return items.filter { seen.insert(key($0)).inserted }
    }
}
