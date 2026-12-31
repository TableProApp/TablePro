import Foundation
import TableProDatabase
import TableProModels
import TableProPluginKit

// For a plugin that generates its own row writes. A conformance cannot be switched off per instance, so a plugin that
// generates none stays a plain PluginBackedDriver and its writes reach SQLBuilder.
nonisolated class PluginRowWritingDriver: PluginBackedDriver, DriverRowWriting, @unchecked Sendable {
    let rowIdentity: RowIdentity

    init(
        plugin: any PluginDatabaseDriver,
        dialedHosts: [String],
        queryTimeoutSeconds: Int? = nil,
        rowIdentity: RowIdentity,
        readsOnly: @escaping @Sendable (String) -> Bool,
        provesReads: Bool = false,
        cancelsRunningRequest: (@Sendable () -> Void)? = nil
    ) {
        self.rowIdentity = rowIdentity
        super.init(
            plugin: plugin,
            dialedHosts: dialedHosts,
            queryTimeoutSeconds: queryTimeoutSeconds,
            readsOnly: readsOnly,
            provesReads: provesReads,
            cancelsRunningRequest: cancelsRunningRequest
        )
    }

    func updateWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        originalRow: [String?],
        documentLocator: String?,
        changes: [(column: String, value: String?)]
    ) throws -> [PluginRowWrite] {
        let original = originalRow.map(PluginCellValue.init(optionalText:))
        let cellChanges = changes.compactMap { change -> (Int, String, PluginCellValue, PluginCellValue)? in
            guard let index = columns.firstIndex(of: change.column) else { return nil }
            let old = index < original.count ? original[index] : .null
            return (index, change.column, old, PluginCellValue(optionalText: change.value))
        }
        let rowChange = PluginRowChange(rowIndex: 0, type: .update, cellChanges: cellChanges, originalRow: original)
        return try generate(
            table: table, schema: schema, columns: columns, changes: [rowChange],
            context: Self.context(columnTypes: columnTypes, locators: [documentLocator])
        )
    }

    func deleteWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        rows: [RowLocator]
    ) throws -> [PluginRowWrite] {
        let changes = rows.enumerated().map { index, locator in
            PluginRowChange(
                rowIndex: index, type: .delete, cellChanges: [],
                originalRow: locator.row.map(PluginCellValue.init(optionalText:))
            )
        }
        return try generate(
            table: table, schema: schema, columns: columns, changes: changes, deleted: Set(rows.indices),
            context: Self.context(columnTypes: columnTypes, locators: rows.map(\.documentLocator))
        )
    }

    private static func context(columnTypes: [String: String], locators: [String?]) -> PluginRowWriteContext {
        var context = PluginRowWriteContext()
        context.columnTypeNames = columnTypes
        for (index, locator) in locators.enumerated() {
            context.rowLocators[index] = locator
        }
        return context
    }

    func insertWrites(
        table: String,
        schema: String?,
        columns: [String],
        columnTypes: [String: String],
        values: [(column: String, value: String?)]
    ) throws -> [PluginRowWrite] {
        // A plugin that does not read the default mark reads this text as "leave the column out", so it cannot store it.
        if !plugin.capabilities.contains(.columnDefaultMarks), values.contains(where: { $0.value == Self.defaultSentinel }) {
            throw DatabaseError(message: String(format: String(
                localized: "The text %@ cannot be inserted: this database reads it as the column's default."
            ), Self.defaultSentinel))
        }
        let given = Dictionary(values.map { ($0.column, $0.value) }, uniquingKeysWith: { _, last in last })
        let row = columns.map { column -> PluginCellValue in
            guard let value = given[column] else { return .text(Self.defaultSentinel) }
            return PluginCellValue(optionalText: value)
        }
        var rowChange = PluginRowChange(rowIndex: 0, type: .insert, cellChanges: [], originalRow: nil)
        let defaulted = Set(columns.indices.filter { given[columns[$0]] == nil })
        rowChange.defaultColumns = defaulted.isEmpty ? nil : defaulted
        return try generate(
            table: table, schema: schema, columns: columns, changes: [rowChange], inserted: [0: row],
            context: Self.context(columnTypes: columnTypes, locators: [])
        )
    }

    // A write with a lookup runs only on the rows the lookup finds, the way the Mac's DataWriteExecutor runs it.
    func run(_ writes: [PluginRowWrite]) async throws -> Int {
        let plugin = plugin
        return try await inSessionDatabase {
            var affected = 0
            for write in writes {
                var parameters = write.parameters
                if let lookup = write.lookup {
                    let found = try await Self.rows(lookup.query, lookup.parameters, on: plugin)
                    guard found.count == lookup.rowCount else {
                        throw found.count < lookup.rowCount ? RowChangeRefusal.rowNotFound : RowChangeRefusal.identicalRows
                    }
                    if lookup.pinsRows {
                        parameters += found.flatMap { $0 }
                    }
                }
                let result = parameters.isEmpty
                    ? try await plugin.execute(query: write.statement)
                    : try await plugin.executeParameterized(query: write.statement, parameters: parameters)
                affected += max(result.rowsAffected, 0)
                if let lookup = write.lookup, let check = lookup.check,
                   try await !Self.rows(check, lookup.checkParameters, on: plugin).isEmpty {
                    throw RowChangeRefusal.notApplied
                }
            }
            return affected
        }
    }

    private static func rows(
        _ query: String,
        _ parameters: [PluginCellValue],
        on plugin: any PluginDatabaseDriver
    ) async throws -> [[PluginCellValue]] {
        parameters.isEmpty
            ? try await plugin.execute(query: query).rows
            : try await plugin.executeParameterized(query: query, parameters: parameters).rows
    }

    private static var cannotWrite: DatabaseError {
        DatabaseError(message: String(localized: "This database cannot write this change from iPhone or iPad."))
    }

    // What a column left at its default holds, for a plugin built before `PluginRowChange.defaultColumns`.
    static let defaultSentinel = "__DEFAULT__"

    private func generate(
        table: String,
        schema: String?,
        columns: [String],
        changes: [PluginRowChange],
        inserted: [Int: [PluginCellValue]] = [:],
        deleted: Set<Int> = [],
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite] {
        guard let writes = try pluginRowWrites(
            table: table, schema: schema, columns: columns, changes: changes, inserted: inserted, deleted: deleted,
            context: context
        ) else {
            throw Self.cannotWrite
        }
        return writes
    }

    func pluginRowWrites(
        table: String,
        schema: String?,
        columns: [String],
        changes: [PluginRowChange],
        inserted: [Int: [PluginCellValue]],
        deleted: Set<Int>,
        context: PluginRowWriteContext
    ) throws -> [PluginRowWrite]? {
        try plugin.generateRowWrites(
            table: table,
            schema: schema,
            columns: columns,
            primaryKeyColumns: [],
            changes: changes,
            insertedRowData: inserted,
            deletedRowIndices: deleted,
            insertedRowIndices: Set(inserted.keys),
            context: context
        )
    }
}

nonisolated private extension PluginCellValue {
    init(optionalText value: String?) {
        self = value.map { .text($0) } ?? .null
    }
}
