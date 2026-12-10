import CryptoKit
import Foundation

// MARK: - Table Node

struct ERTableNode: Identifiable, Equatable, Sendable {
    let id: UUID
    let tableName: String
    let columns: [ERColumnDisplay]
    var displayColumns: [ERColumnDisplay]
    var clusterId: Int?
    var isJunctionTable: Bool = false
}

struct ERColumnDisplay: Identifiable, Equatable, Sendable {
    let id: String
    let name: String
    let dataType: String
    let isPrimaryKey: Bool
    let isForeignKey: Bool
    let isNullable: Bool
    var stagedEdit: ERStagedEdit?
}

enum ERStagedEdit: Sendable, Equatable {
    case added
    case dropped
    case modified
}

// MARK: - Edge

enum ERCardinality: Sendable {
    case oneToOne
    case zeroOrOneToOne
    case manyToOne
    case zeroOrManyToOne
    case manyToMany
}

struct ERColumnPair: Hashable, Sendable {
    let from: String
    let to: String
}

// One foreign key constraint, its column pairs in key order. A collapsed junction has no pairs.
struct EREdge: Identifiable, Equatable, Sendable {
    let id: UUID
    let fkName: String
    let fromTable: String
    let toTable: String
    var columns: [ERColumnPair]
    let cardinality: ERCardinality
    var stagedEdit: ERStagedEdit?

    var fromColumns: [String] { columns.map(\.from) }
    var toColumns: [String] { columns.map(\.to) }
}

// MARK: - Graph

struct ERDiagramGraph: Sendable {
    var nodes: [ERTableNode]
    var edges: [EREdge]
    var nodeIndex: [CatalogName: UUID]
    var junctionTableIds: Set<UUID> = []
    var manyToManyEdges: [EREdge] = []
    // Keys that draw no edge: into another schema, or to a table the diagram does not show.
    var undrawnForeignKeyNames: [CatalogName: Set<String>] = [:]

    static let empty = ERDiagramGraph(nodes: [], edges: [], nodeIndex: [:])

    func projected(collapseJunctions: Bool) -> ERDiagramGraph {
        guard collapseJunctions, !junctionTableIds.isEmpty else { return self }

        let visibleNodes = nodes.filter { !junctionTableIds.contains($0.id) }
        let visibleNodeIndex = visibleNodes.reduce(into: [CatalogName: UUID]()) { result, node in
            result[CatalogName(node.tableName)] = node.id
        }
        let visibleEdges = edges.filter { edge in
            guard let fromId = nodeId(of: edge.fromTable), let toId = nodeId(of: edge.toTable) else { return false }
            return !junctionTableIds.contains(fromId) && !junctionTableIds.contains(toId)
        }

        return ERDiagramGraph(
            nodes: visibleNodes,
            edges: visibleEdges + manyToManyEdges,
            nodeIndex: visibleNodeIndex,
            junctionTableIds: junctionTableIds,
            manyToManyEdges: manyToManyEdges,
            undrawnForeignKeyNames: undrawnForeignKeyNames
        )
    }

    func nodeId(of table: String) -> UUID? {
        nodeIndex[CatalogName(table)]
    }

    // The diagram without some of its objects (views, when the reader hides them) and every line that touches one.
    func hiding(_ hidden: (ERTableNode) -> Bool) -> ERDiagramGraph {
        let kept = nodes.filter { !hidden($0) }
        guard kept.count != nodes.count else { return self }
        let index = kept.reduce(into: [CatalogName: UUID]()) { result, node in
            result[CatalogName(node.tableName)] = node.id
        }
        let visible = { (edge: EREdge) in
            index[CatalogName(edge.fromTable)] != nil && index[CatalogName(edge.toTable)] != nil
        }
        return ERDiagramGraph(
            nodes: kept,
            edges: edges.filter(visible),
            nodeIndex: index,
            junctionTableIds: junctionTableIds,
            manyToManyEdges: manyToManyEdges.filter(visible),
            undrawnForeignKeyNames: undrawnForeignKeyNames
        )
    }
}

// MARK: - Graph Builder

enum ERDiagramGraphBuilder {
    static func build(
        allColumns: [CatalogName: [ColumnInfo]],
        allForeignKeys: [CatalogName: [ForeignKeyInfo]],
        allIndexes: [CatalogName: [IndexInfo]] = [:],
        isLocal: (ForeignKeyInfo) -> Bool = { _ in true }
    ) -> ERDiagramGraph {
        let allForeignKeys = ForeignKeyCatalogNames.canonicalized(
            allForeignKeys,
            columns: allColumns.mapValues { $0.map(\.name) }
        )
        // A key into another schema still badges its column, but draws no edge to a same-named local table.
        let localForeignKeys = allForeignKeys.mapValues { $0.filter(isLocal) }
        var nodeIndex: [CatalogName: UUID] = [:]
        var nodes: [ERTableNode] = []

        // Column names compare by their bytes, as a catalog keeps them: `é` and `e` with a combining accent are two.
        let fkColumnsByTable: [CatalogName: Set<CatalogName>] = allForeignKeys.mapValues { fks in
            Set(fks.map { CatalogName($0.column) })
        }
        let nullabilityByTable: [CatalogName: [CatalogName: Bool]] = allColumns.mapValues { columns in
            Dictionary(columns.map { (CatalogName($0.name), $0.isNullable) }, uniquingKeysWith: { first, _ in first })
        }
        let uniqueSetsByTable: [CatalogName: [Set<CatalogName>]] = allColumns.reduce(into: [:]) { result, entry in
            let (tableName, columns) = entry
            result[tableName] = uniqueColumnSets(
                primaryKey: columns.filter(\.isPrimaryKey).map(\.name),
                uniqueIndexes: (allIndexes[tableName] ?? [])
                    .filter { $0.isUnique && $0.whereClause == nil }
                    .map(\.columns)
            )
        }

        var junctionTableIds: Set<UUID> = []

        for key in allColumns.keys.sorted() {
            let tableName = key.text
            let id = stableId(for: tableName)
            nodeIndex[key] = id

            let columns = allColumns[key] ?? []
            let fkColumns = fkColumnsByTable[key] ?? []

            let displayColumns = columns.map { col in
                ERColumnDisplay(
                    id: "\(tableName).\(col.name)",
                    name: col.name,
                    dataType: col.dataType,
                    isPrimaryKey: col.isPrimaryKey,
                    isForeignKey: fkColumns.contains(CatalogName(col.name)),
                    isNullable: col.isNullable
                )
            }

            let isJunction = junctionParents(
                columns: columns,
                foreignKeys: localForeignKeys[key] ?? []
            ) != nil
            if isJunction { junctionTableIds.insert(id) }

            nodes.append(ERTableNode(
                id: id,
                tableName: tableName,
                columns: displayColumns,
                displayColumns: displayColumns,
                clusterId: nil,
                isJunctionTable: isJunction
            ))
        }

        var edges: [EREdge] = []
        var undrawn: [CatalogName: Set<String>] = [:]
        for key in allForeignKeys.keys {
            let drawn = (localForeignKeys[key] ?? []).filter { nodeIndex[CatalogName($0.referencedTable)] != nil }
            let names = Set((allForeignKeys[key] ?? []).map(\.name)).subtracting(drawn.map(\.name))
            if !names.isEmpty { undrawn[key] = names }
        }

        // Sorted, because a dictionary's order changes per launch and decides port order on ties.
        for key in localForeignKeys.keys.sorted() {
            let tableName = key.text
            let drawable = (localForeignKeys[key] ?? []).filter { nodeIndex[CatalogName($0.referencedTable)] != nil }
            for constraint in ForeignKeyConstraint.grouped(drawable) {
                edges.append(EREdge(
                    id: edgeId(
                        table: tableName,
                        name: constraint.name,
                        referencedTable: constraint.referencedTable,
                        columns: constraint.columns
                    ),
                    fkName: constraint.name,
                    fromTable: tableName,
                    toTable: constraint.referencedTable,
                    columns: constraint.columns,
                    cardinality: cardinality(
                        of: constraint.columns.map(\.from),
                        uniqueSets: uniqueSetsByTable[key] ?? [],
                        isNullable: { nullabilityByTable[key]?[CatalogName($0)] }
                    )
                ))
            }
        }

        let manyToManyEdges = buildManyToManyEdges(
            allColumns: allColumns,
            allForeignKeys: localForeignKeys,
            nodeIndex: nodeIndex
        )

        let clusters = ERClusterAnalyzer.assignClusters(nodes: nodes, edges: edges, nodeIndex: nodeIndex)
        let clusteredNodes = nodes.map { node -> ERTableNode in
            var updated = node
            updated.clusterId = clusters[node.id]
            return updated
        }

        return ERDiagramGraph(
            nodes: clusteredNodes,
            edges: edges,
            nodeIndex: nodeIndex,
            junctionTableIds: junctionTableIds,
            manyToManyEdges: manyToManyEdges,
            undrawnForeignKeyNames: undrawn
        )
    }

    // A key with no name is told apart by its columns.
    static func edgeId(table: String, name: String, referencedTable: String, columns: [ERColumnPair]) -> UUID {
        stableId(of: [table, name, referencedTable] + (name.isEmpty ? columns.map(\.from) : []))
    }

    // Each part is prefixed by its length, since a name may hold any separator: the key `a.b` into `c`
    // and the key `a` into `b.c` are two keys.
    static func stableId(of parts: [String]) -> UUID {
        stableId(for: "fk|" + parts.map { "\($0.utf8.count):\($0)" }.joined(separator: "|"))
    }

    static func uniqueColumnSets(primaryKey: [String], uniqueIndexes: [[String]]) -> [Set<CatalogName>] {
        var sets = uniqueIndexes.filter { !$0.isEmpty }.map { Set($0.map { CatalogName($0) }) }
        if !primaryKey.isEmpty {
            sets.append(Set(primaryKey.map { CatalogName($0) }))
        }
        return sets
    }

    // A key holding every column of a unique set is unique itself. Under MATCH SIMPLE, the default, a
    // row with any null key column needs no parent, so the key is mandatory only when none can be null.
    static func cardinality(
        of columns: [String],
        uniqueSets: [Set<CatalogName>],
        isNullable: (String) -> Bool?
    ) -> ERCardinality {
        let keyColumns = Set(columns.map { CatalogName($0) })
        let isUnique = !keyColumns.isEmpty && uniqueSets.contains { $0.isSubset(of: keyColumns) }
        let isMandatory = !columns.isEmpty && columns.allSatisfy { isNullable($0) == false }
        return cardinality(isUnique: isUnique, isMandatory: isMandatory)
    }

    static func cardinality(isUnique: Bool, isMandatory: Bool) -> ERCardinality {
        switch (isUnique, isMandatory) {
        case (true, true): return .oneToOne
        case (true, false): return .zeroOrOneToOne
        case (false, true): return .manyToOne
        case (false, false): return .zeroOrManyToOne
        }
    }

    private static func junctionParents(
        columns: [ColumnInfo],
        foreignKeys: [ForeignKeyInfo]
    ) -> (String, String)? {
        let pkColumns = Set(columns.filter { $0.isPrimaryKey }.map(\.name))
        guard pkColumns.count >= 2 else { return nil }

        let fkColumns = Set(foreignKeys.map(\.column))
        guard pkColumns.isSubset(of: fkColumns) else { return nil }

        var orderedParents: [String] = []
        for fk in foreignKeys where pkColumns.contains(fk.column) {
            if !orderedParents.contains(where: { CatalogName.same($0, fk.referencedTable) }) {
                orderedParents.append(fk.referencedTable)
            }
        }
        guard orderedParents.count == 2 else { return nil }
        return (orderedParents[0], orderedParents[1])
    }

    private static func buildManyToManyEdges(
        allColumns: [CatalogName: [ColumnInfo]],
        allForeignKeys: [CatalogName: [ForeignKeyInfo]],
        nodeIndex: [CatalogName: UUID]
    ) -> [EREdge] {
        var edges: [EREdge] = []
        for key in allColumns.keys.sorted() {
            let tableName = key.text
            guard let (parentA, parentB) = junctionParents(
                columns: allColumns[key] ?? [],
                foreignKeys: allForeignKeys[key] ?? []
            ) else { continue }
            guard nodeIndex[CatalogName(parentA)] != nil, nodeIndex[CatalogName(parentB)] != nil else { continue }

            edges.append(EREdge(
                id: stableId(for: "mn.\(tableName)"),
                fkName: tableName,
                fromTable: parentA,
                toTable: parentB,
                columns: [],
                cardinality: .manyToMany
            ))
        }
        return edges
    }

    static func stableId(for name: String) -> UUID {
        let hash = SHA256.hash(data: Data(name.utf8))
        var bytes = [UInt8](hash.prefix(16))
        // Set UUID version 8 (custom, SHA-256) and variant bits for RFC 4122 compliance
        bytes[6] = (bytes[6] & 0x0F) | 0x80
        bytes[8] = (bytes[8] & 0x3F) | 0x80
        return UUID(uuid: (
            bytes[0], bytes[1], bytes[2], bytes[3],
            bytes[4], bytes[5], bytes[6], bytes[7],
            bytes[8], bytes[9], bytes[10], bytes[11],
            bytes[12], bytes[13], bytes[14], bytes[15]
        ))
    }
}

// A composite key arrives as one row per column under one name, in key order.
struct ForeignKeyConstraint: Equatable {
    let name: String
    let referencedTable: String
    var columns: [ERColumnPair]

    // A key with no name has nothing to group by, so each of its rows stands alone.
    static func grouped(_ rows: [ForeignKeyInfo]) -> [ForeignKeyConstraint] {
        var order: [[CatalogName]] = []
        var byIdentity: [[CatalogName]: ForeignKeyConstraint] = [:]
        for (offset, row) in rows.enumerated() {
            let identity = row.name.isEmpty
                ? [CatalogName(""), CatalogName(row.referencedTable), CatalogName(String(offset))]
                : [CatalogName(row.name), CatalogName(row.referencedTable)]
            let pair = ERColumnPair(from: row.column, to: row.referencedColumn)
            if var existing = byIdentity[identity] {
                // By the names' bytes, as a catalog names columns: `é` and `e` with a combining accent are two.
                let isRepeat = existing.columns.contains {
                    CatalogName.same($0.from, pair.from) && CatalogName.same($0.to, pair.to)
                }
                if !isRepeat {
                    existing.columns.append(pair)
                    byIdentity[identity] = existing
                }
            } else {
                order.append(identity)
                byIdentity[identity] = ForeignKeyConstraint(
                    name: row.name, referencedTable: row.referencedTable, columns: [pair]
                )
            }
        }
        return order.compactMap { byIdentity[$0] }
    }
}
