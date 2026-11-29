//
//  ERDiagramStagedOverlay.swift
//  TablePro
//

import Foundation

// An edited table is drawn from its working copy, so an added, dropped or renamed column or key stays on
// the canvas, marked, until the save lands.
enum ERDiagramStagedOverlay {
    struct TableEdits: Sendable, Equatable {
        var columns: [EditableColumnDefinition]
        var foreignKeys: [EditableForeignKeyDefinition]
        var columnEdits: [UUID: ERStagedEdit] = [:]
        var foreignKeyEdits: [UUID: ERStagedEdit] = [:]
        // A key still names a column by the name it had before a staged rename.
        var renamedColumns: [String: String] = [:]
        var uniqueColumnSets: [Set<CatalogName>] = []

        func displayName(of column: String) -> String {
            renamedColumns[column] ?? column
        }

        // A key staged here already names the columns as they will be; only a saved key names them as
        // they were before a rename.
        func displayName(of column: String, inKey key: EditableForeignKeyDefinition) -> String {
            foreignKeyEdits[key.id] == .added ? column : displayName(of: column)
        }
    }

    static func apply(_ edits: [CatalogName: TableEdits], to graph: ERDiagramGraph) -> ERDiagramGraph {
        guard !edits.isEmpty else { return graph }
        var result = graph
        let names = CatalogSpellings(graph: graph, edits: edits)
        // An edited junction table stays drawn, or collapsing it would hide its staged keys.
        let editedIds = Set(edits.keys.compactMap { graph.nodeIndex[$0] })
        result.junctionTableIds.subtract(editedIds)
        result.manyToManyEdges.removeAll { edits[CatalogName($0.fkName)] != nil }
        result.nodes = graph.nodes.map { node in
            guard let tableEdits = edits[CatalogName(node.tableName)] else { return node }
            return overlaid(node, with: tableEdits, names: names)
        }

        var baseEdges: [[CatalogName]: EREdge] = [:]
        for edge in graph.edges where baseEdges[identity(of: edge)] == nil {
            baseEdges[identity(of: edge)] = edge
        }
        var edges = graph.edges
            .filter { edits[CatalogName($0.fromTable)] == nil }
            .map { renamingReferencedColumns(of: $0, edits: edits) }
        for (table, tableEdits) in edits.sorted(by: { $0.key < $1.key }) {
            edges += overlaidEdges(of: table, with: tableEdits, in: edits, graph: graph, names: names, baseEdges: baseEdges)
        }
        result.edges = edges
        return result
    }

    private static func overlaid(_ node: ERTableNode, with edits: TableEdits, names: CatalogSpellings) -> ERTableNode {
        let keyColumns = Set(
            edits.foreignKeys
                .filter { edits.foreignKeyEdits[$0.id] != .dropped }
                .flatMap { key in
                    key.columns.map { CatalogName(edits.displayName(of: names.column($0, in: node.tableName), inKey: key)) }
                }
        )
        let columns = edits.columns.map { column in
            ERColumnDisplay(
                id: "\(node.tableName).\(column.name)",
                name: column.name,
                dataType: column.dataType,
                isPrimaryKey: column.isPrimaryKey,
                isForeignKey: keyColumns.contains(CatalogName(column.name)),
                isNullable: column.isNullable,
                stagedEdit: edits.columnEdits[column.id]
            )
        }
        return ERTableNode(
            id: node.id,
            tableName: node.tableName,
            columns: columns,
            displayColumns: columns,
            clusterId: node.clusterId,
            isJunctionTable: node.isJunctionTable
        )
    }

    // The working copy is read per table and keeps the driver's spelling, which SQLite takes from the
    // REFERENCES clause, so it is matched to the diagram's tables and columns the way the graph was.
    private static func overlaidEdges(
        of table: CatalogName,
        with edits: TableEdits,
        in allEdits: [CatalogName: TableEdits],
        graph: ERDiagramGraph,
        names: CatalogSpellings,
        baseEdges: [[CatalogName]: EREdge]
    ) -> [EREdge] {
        let undrawn = graph.undrawnForeignKeyNames[table] ?? []
        let nullability = Dictionary(
            edits.columns.map { (CatalogName($0.name), $0.isNullable) },
            uniquingKeysWith: { first, _ in first }
        )
        var edges: [EREdge] = []
        for foreignKey in edits.foreignKeys {
            let edge: EREdge
            let mark = edits.foreignKeyEdits[foreignKey.id]
            // A saved key into another schema draws nothing, even when a table here shares its target's name.
            if mark != .added, undrawn.contains(foreignKey.name) { continue }
            guard let referencedTable = names.table(foreignKey.referencedTable) else { continue }
            let columns = foreignKey.columns.enumerated().map { offset, column in
                let referenced = foreignKey.referencedColumns.indices.contains(offset)
                    ? foreignKey.referencedColumns[offset]
                    : ""
                return ERColumnPair(
                    from: edits.displayName(of: names.column(column, in: table.text), inKey: foreignKey),
                    to: names.column(referenced, in: referencedTable)
                )
            }
            // A key added in place of a dropped one with its name is a separate relationship.
            let base = mark == .added
                ? nil
                : baseEdges[identity(table: table.text, name: foreignKey.name, referencedTable: referencedTable, columns: columns)]
            edge = EREdge(
                id: base?.id ?? ERDiagramGraphBuilder.stableId(
                    of: [table.text, foreignKey.name, referencedTable, foreignKey.id.uuidString]
                ),
                fkName: foreignKey.name,
                fromTable: table.text,
                toTable: referencedTable,
                columns: columns,
                cardinality: base?.cardinality ?? ERDiagramGraphBuilder.cardinality(
                    of: columns.map(\.from),
                    uniqueSets: edits.uniqueColumnSets,
                    isNullable: { nullability[CatalogName($0)] }
                ),
                stagedEdit: mark
            )
            edges.append(mark == .added ? edge : renamingReferencedColumns(of: edge, edits: allEdits))
        }
        return edges
    }

    // A staged rename moves the referenced end of every saved key into the column, from any table.
    private static func renamingReferencedColumns(of edge: EREdge, edits: [CatalogName: TableEdits]) -> EREdge {
        guard let referenced = edits[CatalogName(edge.toTable)], !referenced.renamedColumns.isEmpty else { return edge }
        var renamed = edge
        renamed.columns = edge.columns.map { ERColumnPair(from: $0.from, to: referenced.displayName(of: $0.to)) }
        return renamed
    }

    private static func identity(of edge: EREdge) -> [CatalogName] {
        identity(table: edge.fromTable, name: edge.fkName, referencedTable: edge.toTable, columns: edge.columns)
    }

    // A key with no name is told apart by its columns, as the graph builder does.
    private static func identity(table: String, name: String, referencedTable: String, columns: [ERColumnPair]) -> [CatalogName] {
        let key = [CatalogName(table), CatalogName(name), CatalogName(referencedTable)]
        return name.isEmpty ? key + columns.map { CatalogName($0.from) } : key
    }

    // A column staged in this save is matched as written first, so a new `ID` beside a saved `id`
    // keeps its own name; a saved one keeps the name a key still uses before its rename.
    private struct CatalogSpellings {
        private let tables: ForeignKeyCatalogNames.Lookup
        private let columns: [CatalogName: ForeignKeyCatalogNames.Lookup]

        init(graph: ERDiagramGraph, edits: [CatalogName: TableEdits]) {
            tables = ForeignKeyCatalogNames.Lookup(graph.nodes.map(\.tableName))
            columns = Dictionary(
                graph.nodes.map { node in
                    let table = CatalogName(node.tableName)
                    let working = edits[table]?.columns.map(\.name) ?? []
                    return (table, ForeignKeyCatalogNames.Lookup(node.columns.map(\.name) + working))
                },
                uniquingKeysWith: { first, _ in first }
            )
        }

        func table(_ name: String) -> String? {
            tables.canonical(name)
        }

        func column(_ name: String, in table: String) -> String {
            columns[CatalogName(table)]?.canonical(name) ?? name
        }
    }
}

extension ERDiagramStagedOverlay.TableEdits {
    @MainActor
    init(_ manager: StructureChangeManager) {
        columns = manager.workingColumns
        foreignKeys = manager.workingForeignKeys
        uniqueColumnSets = ERDiagramGraphBuilder.uniqueColumnSets(
            primaryKey: manager.workingColumns.filter(\.isPrimaryKey).map(\.name),
            uniqueIndexes: manager.workingIndexes.filter { $0.isUnique && $0.whereClause == nil }.map(\.columns)
        )
        for change in manager.pendingChanges.values {
            switch change {
            case .addColumn(let column):
                columnEdits[column.id] = .added
            case .modifyColumn(let old, let column):
                columnEdits[column.id] = .modified
                if old.name != column.name {
                    renamedColumns[old.name] = column.name
                }
            case .deleteColumn(let column):
                columnEdits[column.id] = .dropped
            case .addForeignKey(let foreignKey):
                foreignKeyEdits[foreignKey.id] = .added
            case .modifyForeignKey(_, let foreignKey):
                foreignKeyEdits[foreignKey.id] = .modified
            case .deleteForeignKey(let foreignKey):
                foreignKeyEdits[foreignKey.id] = .dropped
            case .addIndex, .modifyIndex, .deleteIndex, .addCheckConstraint, .modifyCheckConstraint,
                 .deleteCheckConstraint, .modifyPrimaryKey, .modifyTableComment, .modifyTableCharacterSet,
                 .modifyAutoIncrement:
                continue
            }
        }
    }
}
