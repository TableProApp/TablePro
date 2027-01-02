//
//  RowChangeStatementFactory.swift
//  TablePro
//
//  Turns a set of row changes into statements for the engine in front of it.
//
//  This used to live inside DataChangeManager, which is @MainActor and @Observable and owns the
//  undo stack, so nothing but a live edit session could ask for a statement. Data Rewind needs
//  the same answer for a change set it read back from disk, so the generation moved here and the
//  manager delegates. A plugin that implements generateRowWrites therefore serves both paths, and
//  both are held to RowWriteCoverage: a pending change no statement writes refuses the save.
//

import Foundation
import TableProPluginKit
import TableProSQLGrammar

// The statements that put deleted rows back, with what has to run around them outside the transaction.
struct RestoreStatements {
    let statements: [ParameterizedStatement]
    // One per statement.
    let lookups: [RowLookup?]
    // Run before the transaction opens and after it ends, on the same session: SQL Server's `IDENTITY_INSERT`.
    let prologue: [String]
    let epilogue: [String]

    init(
        statements: [ParameterizedStatement],
        lookups: [RowLookup?]? = nil,
        prologue: [String] = [],
        epilogue: [String] = []
    ) {
        self.statements = statements
        self.lookups = lookups ?? Array(repeating: nil, count: statements.count)
        self.prologue = prologue
        self.epilogue = epilogue
    }
}

// The statements for a set of row changes, by who wrote them.
enum RowWriteStatements {
    // The host's, each carrying the rows it should touch.
    case counted([AttributedStatement])
    // A driver's, held to a count only where the host can tell how many rows it should touch.
    case driverWritten([DriverWrittenStatement])
}

struct DriverWrittenStatement {
    let statement: ParameterizedStatement
    // The rows a match without a primary key has to find, or nil when nothing vouches for the count.
    let keylessRowCount: Int?
    var kind: RowWriteKind?
    var lookup: RowLookup?
    // A keyed write through a view, held to its one row: the key is the view's answer, not the table's own.
    var keyedRowCount: Int?
    // The driver's own count of the rows the statement matches.
    var matchedRowCount: Int?
    // The changes the driver says the statement writes, as the host staged them.
    var rows: [RowWriteSource] = []
}

@MainActor
struct RowChangeStatementFactory {
    let tableName: String
    let schemaName: String?
    let columns: [String]
    let primaryKeyColumns: [String]
    let generatedColumns: Set<String>
    let rowMatchPolicy: RowMatchPolicy
    // The type each column was read as, by column name, for a driver that writes a value through its column's type.
    let columnTypeNames: [String: String]
    let databaseType: DatabaseType
    let pluginDriver: (any PluginDatabaseDriver)?
    // The `GENERATED ALWAYS` and SQL Server `IDENTITY` columns among `generatedColumns`, which a restore writes back
    // rather than leaving to the server. Nil when the source never said, as a record saved before it was kept.
    let identityColumns: Set<String>?
    var holdsKeyedWritesToOneRow = false
    // From the result each row was read in; a driver that keeps none leaves it empty.
    var rowLocators: [RowID: String] = [:]
    var database: String?

    init(
        tableName: String,
        schemaName: String?,
        columns: [String],
        primaryKeyColumns: [String],
        generatedColumns: Set<String> = [],
        rowMatchPolicy: RowMatchPolicy = .none,
        columnTypeNames: [String: String] = [:],
        databaseType: DatabaseType,
        pluginDriver: (any PluginDatabaseDriver)?,
        identityColumns: Set<String>? = []
    ) {
        self.tableName = tableName
        self.schemaName = schemaName
        self.columns = columns
        self.primaryKeyColumns = primaryKeyColumns
        self.generatedColumns = generatedColumns
        self.rowMatchPolicy = rowMatchPolicy
        self.columnTypeNames = columnTypeNames
        self.databaseType = databaseType
        self.pluginDriver = pluginDriver
        self.identityColumns = identityColumns
    }

    func statements(
        for changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]] = [:],
        deletedRowIDs: Set<RowID> = [],
        insertedRowIDs: Set<RowID> = []
    ) throws -> [ParameterizedStatement] {
        switch try rowWriteStatements(
            for: changes,
            insertedRowData: insertedRowData,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs
        ) {
        case .counted(let statements):
            return statements.map(\.statement)
        case .driverWritten(let statements):
            return statements.map(\.statement)
        }
    }

    // A driver's lookups stay with their statements, which cannot run without them.
    func lookedUpStatements(
        for changes: [RowChange],
        deletedRowIDs: Set<RowID> = []
    ) throws -> RestoreStatements {
        switch try rowWriteStatements(for: changes, deletedRowIDs: deletedRowIDs) {
        case .counted(let statements):
            return RestoreStatements(statements: statements.map(\.statement))
        case .driverWritten(let statements):
            return RestoreStatements(statements: statements.map(\.statement), lookups: statements.map(\.lookup))
        }
    }

    // Split into save steps first, so the refusals, every writer, the preview and the coverage see what runs.
    func rowWriteStatements(
        for changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]] = [:],
        deletedRowIDs: Set<RowID> = [],
        insertedRowIDs: Set<RowID> = []
    ) throws -> RowWriteStatements {
        let steps = RowChange.saveSteps(
            changes, keyColumns: Set(primaryKeyColumns.compactMap { columns.firstIndex(of: $0) })
        )
        try refuseRoundedNumbers(in: steps, insertedRowData: insertedRowData)
        try refuseServerOwnedEdits(in: steps)
        try refuseDefaultOnUpdate(in: steps)
        try refuseUnwritableExpressions(in: steps, insertedRowData: insertedRowData)
        try refuseMisdimensionedVectors(in: steps, insertedRowData: insertedRowData)
        let insertedRowData = insertedRowData.mapValues(leavingServerOwnedColumnsToTheServer)
        let changes = steps.map { markingServerOwnedDefaults($0, in: insertedRowData) }
        if let driverStatements = try pluginRowWrites(
            for: changes,
            insertedRowData: insertedRowData,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs
        ) {
            return .driverWritten(driverStatements)
        }
        return .counted(
            try hostStatements(
                for: changes,
                insertedRowData: insertedRowData,
                deletedRowIDs: deletedRowIDs,
                insertedRowIDs: insertedRowIDs
            )
        )
    }

    // As a key it can name another row, and written back it replaces the number with text.
    private func refuseRoundedNumbers(
        in changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) throws {
        guard databaseType == .cloudflareD1 else { return }
        func refuse(_ value: PluginCellValue?, in column: String, kind: RowWriteKind) throws {
            guard case .text(let text)? = value,
                  RoundedNumberText.isRounded(text, columnType: columnTypeNames[column]) else { return }
            throw DataWriteError.changeRefused(
                table: tableName, kind: kind, reason: RoundedNumberText.refusal(column: column)
            )
        }
        let matched = primaryKeyColumns.isEmpty
            ? columns.filter { !rowMatchPolicy.excludedColumns.contains($0) }
            : primaryKeyColumns
        for change in changes {
            let kind: RowWriteKind = switch change.type {
            case .insert: .insert
            case .update: .update
            case .delete: .delete
            }
            if change.type == .insert {
                for (column, value) in zip(columns, insertedRowData[change.rowID] ?? []) {
                    try refuse(value, in: column, kind: kind)
                }
                continue
            }
            for column in matched {
                let edited = change.cellChanges.first { $0.columnName == column }?.oldValue
                let loaded = columns.firstIndex(of: column).flatMap { change.originalRow?[safe: $0] }
                try refuse(loaded ?? edited, in: column, kind: kind)
            }
            for cell in change.cellChanges {
                try refuse(cell.newValue, in: cell.columnName, kind: kind)
            }
        }
    }

    // A value staged for a column the server owns can never be written, however it got staged: the grid offers no
    // editor for one, but the set of such columns is empty until the table's schema arrives, and an edit made in
    // that window survives its arrival. Sending it fails on the server (SQL Server Msg 8102 for an `IDENTITY`), and a
    // generator that quietly drops it saves less than the user asked for, so the save is refused with the column
    // named instead.
    private func refuseServerOwnedEdits(in changes: [RowChange]) throws {
        for change in changes where change.type == .update {
            guard let owned = change.cellChanges.first(where: { generatedColumns.contains($0.columnName) }) else {
                continue
            }
            throw DataWriteError.changeRefused(
                table: tableName,
                kind: .update,
                reason: String(
                    format: String(localized: "The server fills in %@, so it cannot be given a value."),
                    owned.columnName
                )
            )
        }
    }

    // Where `SET c = DEFAULT` does not parse, the save is refused naming the column rather than sent to fail.
    private func refuseDefaultOnUpdate(in changes: [RowChange]) throws {
        guard !CellExpressionVocabulary.updateTakesDefault(databaseType) else { return }
        for change in changes where change.type == .update {
            guard let defaulted = change.cellChanges.first(where: {
                $0.newValue.isColumnDefault(isExpression: $0.newIsExpression)
            }) else { continue }
            throw DataWriteError.changeRefused(
                table: tableName,
                kind: .update,
                reason: String(
                    format: String(localized: "This database cannot set %@ back to its default on a saved row."),
                    defaulted.columnName
                )
            )
        }
    }

    // A cell marked as SQL is written unquoted, so its text has to be one this engine's vocabulary holds, spelled
    // exactly, whichever path staged it. A driver that writes its own statements has to say it reads the mark;
    // one that does not would bind the SQL as text.
    private func refuseUnwritableExpressions(
        in changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) throws {
        // A default reaches a driver in the spelling it reads, so only SQL proper has to be SQL this engine runs.
        let marked = changes.flatMap { change in
            Self.markedCells(of: change, insertedRowData: insertedRowData, columns: columns)
        }.filter { $0.value != .columnDefault }
        guard !marked.isEmpty else { return }
        for cell in marked {
            guard case .text(let sql) = cell.value, CellExpressionVocabulary.isCanonical(sql, for: databaseType)
            else {
                throw DataWriteError.changeRefused(
                    table: tableName,
                    kind: cell.kind,
                    reason: String(
                        format: String(localized: "The SQL staged for %@ is not one this database runs as a value."),
                        cell.columnName
                    )
                )
            }
        }
        if let pluginDriver, !pluginDriver.capabilities.contains(.cellExpressions), pluginOwnsStatementGeneration,
           let first = marked.first {
            throw DataWriteError.changeRefused(
                table: tableName,
                kind: first.kind,
                reason: String(
                    format: String(localized: "This database's driver cannot write SQL into %@. Update the driver."),
                    first.columnName
                )
            )
        }
    }

    // The server refuses the whole save with `expected 3 dimensions, not 2`; this names the column first.
    // Text the parser cannot read is left to the server, which owns the grammar.
    private func refuseMisdimensionedVectors(
        in changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) throws {
        let classifier = ColumnTypeClassifier()
        let expected = columnTypeNames.compactMapValues { classifier.classify(rawTypeName: $0).vectorDimensions }
        guard !expected.isEmpty else { return }
        for change in changes where change.type != .delete {
            let kind: RowWriteKind = change.type == .insert ? .insert : .update
            var written = change.cellChanges.filter { !$0.newIsExpression }.map { ($0.columnName, $0.newValue) }
            if change.type == .insert, let stored = insertedRowData[change.rowID] {
                written = zip(columns, stored).enumerated()
                    .filter { !change.expressionColumns.contains($0.offset) }
                    .map { ($0.element.0, $0.element.1) }
            }
            for (columnName, value) in written {
                guard let dimensions = expected[columnName],
                      case .text(let text) = value,
                      let vector = VectorLiteral.parse(text),
                      vector.dimensions != dimensions else { continue }
                throw DataWriteError.changeRefused(
                    table: tableName,
                    kind: kind,
                    reason: String(
                        format: String(localized: "%1$@ takes %2$lld dimensions, and the value has %3$lld."),
                        columnName,
                        dimensions,
                        vector.dimensions
                    )
                )
            }
        }
    }

    private struct MarkedCell {
        let kind: RowWriteKind
        let columnName: String
        let value: PluginCellValue
    }

    // Plugin writers read the mark by column, so every value written into a marked column is checked, not only the
    // change that carries the mark.
    private static func markedCells(
        of change: RowChange,
        insertedRowData: [RowID: [PluginCellValue]],
        columns: [String]
    ) -> [MarkedCell] {
        guard let marked = PluginRowChange.expressionColumns(of: change) else { return [] }
        let kind: RowWriteKind = change.type == .insert ? .insert : .update
        let stored = change.type == .insert ? insertedRowData[change.rowID] : nil
        return marked.sorted().flatMap { index in
            let columnName = columns[safe: index] ?? ""
            var values = change.cellChanges.filter { $0.columnIndex == index }.map(\.newValue)
            if let stored {
                values.append(stored[safe: index] ?? .null)
            }
            if values.isEmpty {
                values = [.null]
            }
            return values.map { MarkedCell(kind: kind, columnName: columnName, value: $0) }
        }
    }

    // A new row leaves every column the server owns to the server, whatever the row was staged with.
    private func leavingServerOwnedColumnsToTheServer(_ values: [PluginCellValue]) -> [PluginCellValue] {
        guard !generatedColumns.isEmpty else { return values }
        return values.enumerated().map { index, value in
            guard columns.indices.contains(index), generatedColumns.contains(columns[index]) else { return value }
            return .columnDefault
        }
    }

    // Whatever SQL the cell held, it now holds the default, which only the mark makes one.
    private func markingServerOwnedDefaults(_ change: RowChange, in insertedRowData: [RowID: [PluginCellValue]]) -> RowChange {
        guard change.type == .insert, !generatedColumns.isEmpty else { return change }
        let owned = Set(columns.indices.filter { generatedColumns.contains(columns[$0]) })
        var marked = change
        marked.expressionColumns.subtract(owned)
        if let values = insertedRowData[change.rowID] {
            marked.expressionColumns.formUnion(owned.filter { values.indices.contains($0) })
        }
        return marked
    }

    // A driver built before `PluginRowChange.defaultColumns` reads its own spelling for a default, so a default reaches
    // every driver spelled that way, with the mark beside it for one that reads the mark.
    private static func spellingDefaultsForDrivers(
        _ changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) -> (changes: [RowChange], insertedRowData: [RowID: [PluginCellValue]], defaults: [RowID: Set<Int>]) {
        var rows = insertedRowData
        var defaults: [RowID: Set<Int>] = [:]
        let spelledChanges = changes.map { change -> RowChange in
            var spelled = change
            if change.type == .insert, var values = rows[change.rowID] {
                for index in change.expressionColumns where values.indices.contains(index) && values[index] == .columnDefault {
                    values[index] = .pluginDefaultMarker
                    spelled.expressionColumns.remove(index)
                    defaults[change.rowID, default: []].insert(index)
                }
                rows[change.rowID] = values
            }
            let defaulted = change.cellChanges.filter { $0.newValue.isColumnDefault(isExpression: $0.newIsExpression) }
            guard !defaulted.isEmpty else { return spelled }
            // A new row's stored values are what a driver writes, so only they mark its defaults.
            if !(change.type == .insert && insertedRowData[change.rowID] != nil) {
                defaults[change.rowID, default: []].formUnion(defaulted.map(\.columnIndex))
            }
            spelled.cellChanges = change.cellChanges.map { cell in
                guard cell.newValue.isColumnDefault(isExpression: cell.newIsExpression) else { return cell }
                return CellChange(
                    columnIndex: cell.columnIndex,
                    columnName: cell.columnName,
                    oldValue: cell.oldValue,
                    newValue: .pluginDefaultMarker,
                    oldIsAbsent: cell.oldIsAbsent,
                    newIsAbsent: cell.newIsAbsent,
                    oldIsExpression: cell.oldIsExpression
                )
            }
            if change.type == .insert, rows[change.rowID] == nil {
                spelled.expressionColumns.subtract(defaulted.map(\.columnIndex))
            }
            return spelled
        }
        return (spelledChanges, rows, defaults)
    }

    private func rowWriteContext(for keyed: PluginKeyedChanges) -> PluginRowWriteContext {
        var context = PluginRowWriteContext()
        context.serverOwnedColumns = generatedColumns
        context.rowMatchExcludedColumns = rowMatchPolicy.excludedColumns
        context.rowMatchTextColumns = rowMatchPolicy.textColumns
        context.columnTypeNames = columnTypeNames
        context.rowLocators = keyed.locators(rowLocators)
        context.database = database
        return context
    }

    private func hostStatements(
        for changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]],
        deletedRowIDs: Set<RowID>,
        insertedRowIDs: Set<RowID>
    ) throws -> [AttributedStatement] {
        var statements = try hostGenerator(schemaName: savedSchemaName).generateAttributedStatements(
            from: changes,
            insertedRowData: insertedRowData,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs
        )
        let unwritten = RowWriteCoverage.unwrittenChanges(
            changes,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs,
            writtenChangeIDs: Set(statements.flatMap(\.changeIDs))
        )
        if let kind = UnwrittenRowCounts(unwritten).leadingKind {
            throw DataWriteError.rowsNotIdentifiable(tableName, kind)
        }
        let sources = Self.sources(of: changes, insertedRowData: insertedRowData)
        for index in statements.indices {
            statements[index].rows = statements[index].changeIDs.compactMap { sources[$0] }
        }
        return statements
    }

    private static func sources(
        of changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) -> [UUID: RowWriteSource] {
        Dictionary(
            changes.map { change in
                (change.id, RowWriteSource(
                    change: change,
                    insertedValues: change.type == .insert ? insertedRowData[change.rowID] : nil
                ))
            },
            uniquingKeysWith: { first, _ in first }
        )
    }

    // Restores a row the user deleted, keeping the identity it had.
    //
    // A plugin's ordinary insert is written for a row the user just added, so it is free to let
    // the server pick the key: MongoDB's drops `_id` on purpose. Replaying that to undo a delete
    // produces a different document rather than the one that went missing, so a driver with its
    // own statement generation has to answer this separately or say it cannot.
    //
    // `absentCells` names, by row index, the fields a row did not have, which stay missing. `valueTypes` gives the types
    // its values held, by column index.
    func restoreStatements(
        rows: [[PluginCellValue]],
        absentCells: [Int: Set<Int>] = [:],
        valueTypes: [Int: [Int: String]] = [:]
    ) throws -> RestoreStatements {
        let restoredIdentity = try identityColumnsToRestore()
        if let pluginDriver {
            let restorable = restorableColumnIndices(keeping: restoredIdentity)
            if let restored = pluginDriver.generateIdentityPreservingInsert(
                table: tableName,
                schema: schemaName,
                columns: restorable.map { columns[$0] },
                primaryKeyColumns: primaryKeyColumns,
                rows: rows.map { row in restorable.map { row.indices.contains($0) ? row[$0] : .null } },
                absentCells: absentCells.mapValues { absent in
                    Set(restorable.indices.filter { absent.contains(restorable[$0]) })
                },
                context: restoreContext(rowCount: rows.count)
            ) {
                if !pluginDriver.capabilities.contains(.columnDefaultMarks) {
                    try refuseRestoredTextDriversReadAsDefault(rows, restorable: restorable)
                }
                try refuseUnfilteredWrites(restored.map { $0.statement })
                return RestoreStatements(statements: restored.map {
                    ParameterizedStatement(sql: $0.statement, parameters: $0.parameters.map(\.asAny))
                })
            }
            if pluginOwnsStatementGeneration {
                throw DataWriteError.identityNotPreservable(databaseType.rawValue)
            }
        }

        let style = restoredIdentity.isEmpty ? nil : ExplicitIdentityInsert.style(for: databaseType)
        if !restoredIdentity.isEmpty, style == nil {
            throw DataWriteError.identityNotPreservable(databaseType.rawValue)
        }

        let generator = try hostGenerator(
            schemaName: schemaName,
            generatedColumns: generatedColumns.subtracting(restoredIdentity),
            insertOverridesSystemValue: style == .overridingSystemValue
        )
        var statements: [ParameterizedStatement] = []
        for (offset, row) in rows.enumerated() {
            let rowID = RowID.existing(offset)
            var change = RowChange(rowID: rowID, type: .insert, cellChanges: [], originalRow: row)
            change.valueTypes = valueTypes[offset] ?? [:]
            let generated = generator.generateStatements(
                from: [change],
                insertedRowData: [rowID: row],
                deletedRowIDs: [],
                insertedRowIDs: [rowID]
            )
            guard let statement = generated.first else {
                throw DataWriteError.statementGenerationFailed(tableName)
            }
            statements.append(statement)
        }

        guard style == .identityInsertSession else { return RestoreStatements(statements: statements) }
        let session = ExplicitIdentityInsert.sessionStatements(for: generator.qualifiedTableName)
        return RestoreStatements(statements: statements, prologue: [session.open], epilogue: [session.close])
    }

    // A rewind keys the row it puts back as `.existing(index)` of `rows`.
    private func restoreContext(rowCount: Int) -> PluginRowWriteContext {
        var context = PluginRowWriteContext()
        context.columnTypeNames = columnTypeNames
        context.database = database
        for index in 0..<rowCount {
            context.rowLocators[index] = rowLocators[.existing(index)]
        }
        return context
    }

    // The columns a restored row is written with: every one but those the server computes, which refuse a value and
    // come back on their own. An identity column stays, because leaving it to the server re-keys the row.
    private func restorableColumnIndices(keeping identity: Set<String>) -> [Int] {
        columns.indices.filter { !generatedColumns.contains(columns[$0]) || identity.contains(columns[$0]) }
    }

    // The identity columns a restored row carries its old value for. A value the server allocated cannot be left to
    // the server, because the row then comes back under a different one. When the source never said which
    // generated columns are identity, an allocated value cannot be told from a computed one, key or not, so a row
    // with any generated column is refused rather than guessed at.
    private func identityColumnsToRestore() throws -> Set<String> {
        guard let identityColumns else {
            guard generatedColumns.isEmpty else {
                throw DataWriteError.identityNotPreservable(databaseType.rawValue)
            }
            return []
        }
        return identityColumns.intersection(generatedColumns).intersection(columns)
    }

    // True when the engine's statements come from the plugin rather than from
    // `SQLStatementGenerator`, which is what decides whether the host may fall back.
    //
    // A driver that throws on the probe is refusing a change it owns, so it still owns the engine.
    var pluginOwnsStatementGeneration: Bool {
        guard let pluginDriver else { return false }
        if pluginDriver.capabilities.contains(.rowWrites) { return true }
        let probe = PluginRowChange(rowIndex: 0, type: .update, cellChanges: [], originalRow: nil)
        do {
            return try pluginDriver.generateRowWrites(
                table: tableName,
                schema: schemaName,
                columns: columns,
                primaryKeyColumns: primaryKeyColumns,
                changes: [probe],
                insertedRowData: [:],
                deletedRowIndices: [],
                insertedRowIndices: [],
                context: PluginRowWriteContext()
            ) != nil
        } catch {
            return true
        }
    }

    private func pluginRowWrites(
        for changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]],
        deletedRowIDs: Set<RowID>,
        insertedRowIDs: Set<RowID>
    ) throws -> [DriverWrittenStatement]? {
        guard let pluginDriver else { return nil }
        let spelled = Self.spellingDefaultsForDrivers(changes, insertedRowData: insertedRowData)
        let keyed = PluginKeyedChanges(
            changes: spelled.changes,
            insertedRowData: spelled.insertedRowData,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs,
            defaultColumns: spelled.defaults
        )
        let writes: [PluginRowWrite]
        do {
            let generated = try pluginDriver.generateRowWrites(
                table: tableName,
                schema: schemaName,
                columns: columns,
                primaryKeyColumns: primaryKeyColumns,
                changes: keyed.changes,
                insertedRowData: keyed.insertedRowData,
                deletedRowIndices: keyed.deletedRowIndices,
                insertedRowIndices: keyed.insertedRowIndices,
                context: rowWriteContext(for: keyed)
            )
            // A driver that writes its own rows never hands one back to the host, whose statements are not its engine's.
            if let generated {
                writes = generated
            } else if pluginDriver.capabilities.contains(.rowWrites) {
                writes = []
            } else {
                return nil
            }
        } catch let refusal as PluginRowWriteRefusal {
            throw DataWriteError.changeRefused(
                table: tableName, kind: keyed.writeKind(ofRowIndex: refusal.rowIndex), reason: refusal.reason
            )
        } catch {
            throw DataWriteError.changeRefused(table: tableName, kind: nil, reason: error.localizedDescription)
        }

        if !pluginDriver.capabilities.contains(.columnDefaultMarks) {
            try refuseTextDriversReadAsDefault(in: changes, insertedRowData: insertedRowData)
        }
        try refuseUnfilteredWrites(writes.map(\.statement))
        let unwritten = RowWriteCoverage.unwrittenChanges(
            changes,
            deletedRowIDs: deletedRowIDs,
            insertedRowIDs: insertedRowIDs,
            writtenChangeIDs: Set(writes.flatMap(\.rowIndices).compactMap { keyed.change(forIndex: $0)?.id })
        )
        guard unwritten.isEmpty else {
            throw DataWriteError.changesNotWritable(table: tableName, unwritten: UnwrittenRowCounts(unwritten))
        }
        // By id from the host's own changes: the driver's copies spell a default as text.
        let sources = Self.sources(of: changes, insertedRowData: insertedRowData)
        return writes.map { write in
            DriverWrittenStatement(
                statement: ParameterizedStatement(sql: write.statement, parameters: write.parameters.map(\.asAny)),
                keylessRowCount: keylessRowCount(of: write, keyed: keyed),
                kind: write.rowIndices.first.flatMap(keyed.writeKind(ofRowIndex:)),
                lookup: write.lookup.map(RowLookup.init),
                keyedRowCount: write.lookup == nil && holdsKeyedWritesToOneRow
                    ? oneRowCount(of: write, keyed: keyed)
                    : nil,
                matchedRowCount: write.expectedRowCount,
                rows: write.rowIndices.compactMap { keyed.change(forIndex: $0).flatMap { sources[$0.id] } }
            )
        }
    }

    // A driver that does not read `PluginRowChange.defaultColumns` may read the text `__DEFAULT__` as the column default,
    // so the text is never handed to one as a value.
    private func refuseTextDriversReadAsDefault(
        in changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]]
    ) throws {
        for change in changes where change.type != .delete {
            var written = change.cellChanges.filter { !$0.newIsExpression }.map { (column: $0.columnName, value: $0.newValue) }
            if change.type == .insert, let stored = insertedRowData[change.rowID] {
                written = zip(columns, stored).enumerated()
                    .filter { !change.expressionColumns.contains($0.offset) }
                    .map { (column: $0.element.0, value: $0.element.1) }
            }
            guard let literal = written.first(where: { $0.value == .pluginDefaultMarker }) else { continue }
            throw textReadAsDefault(in: literal.column, kind: change.type == .insert ? .insert : .update)
        }
    }

    // A rewind puts a deleted row back with the values it held, which can be that text.
    private func refuseRestoredTextDriversReadAsDefault(_ rows: [[PluginCellValue]], restorable: [Int]) throws {
        for row in rows {
            guard let index = restorable.first(where: { row.indices.contains($0) && row[$0] == .pluginDefaultMarker })
            else { continue }
            throw textReadAsDefault(in: columns[index], kind: .insert)
        }
    }

    private func textReadAsDefault(in column: String, kind: RowWriteKind) -> DataWriteError {
        .changeRefused(
            table: tableName,
            kind: kind,
            reason: String(
                format: String(
                    localized: "This database's driver may read the text __DEFAULT__ in %@ as the column default, so it cannot be saved as text."
                ),
                column
            )
        )
    }

    // The host's own generator never writes one, so only a driver's statements are read.
    private func refuseUnfilteredWrites(_ statements: [String]) throws {
        guard PluginManager.shared.editorLanguage(for: databaseType) == .sql else { return }
        let readings = databaseType.lexicalReadings
        for sql in statements {
            // A driver writes no executable comments, so one that set too many to read is read as written.
            let lexings = readings.lexings(of: sql).map { Array($0) }
                ?? readings.distinct(for: sql).map { SQLLexing(grammar: $0, text: sql) }
            for lexing in lexings {
                guard let write = SQLUnfilteredWrite.writes(in: lexing.text, grammar: lexing.grammar).first else {
                    continue
                }
                throw DataWriteError.changeRefused(table: tableName, kind: write.kind, reason: write.reason)
            }
        }
    }

    // A keyless match can find nothing and still succeed, so it is held to its row where the engine's count is real,
    // a lookup that found the row included. Only a statement naming one row: the default `generateRowWrites` puts every
    // row on its first statement.
    private func keylessRowCount(of write: PluginRowWrite, keyed: PluginKeyedChanges) -> Int? {
        primaryKeyColumns.isEmpty ? oneRowCount(of: write, keyed: keyed) : nil
    }

    private func oneRowCount(of write: PluginRowWrite, keyed: PluginKeyedChanges) -> Int? {
        guard DataWriteRowCounts.countsMatchedRows(for: databaseType),
              write.rowIndices.count == 1,
              let row = write.rowIndices.first
        else { return nil }
        switch keyed.writeKind(ofRowIndex: row) {
        case .update, .delete: return 1
        case .insert, nil: return nil
        }
    }

    // A save leaves the table unqualified, as it always has, except in a database attached beside the
    // opened file: no session can be pointed at one, so an unqualified name would reach the main file's
    // table of that name.
    private var savedSchemaName: String? {
        PluginManager.shared.listsAttachedDatabases(for: databaseType) ? schemaName : nil
    }

    // Names the table as the save's own statements do, so both reach the same one. Nil when nothing can be read back.
    func storedRowRead(for operations: [RowWriteOperation], identityColumns: [String]) -> StoredRowRead? {
        // An edit can change a key the server computes, and the row is then under one the app never saw.
        guard generatedColumns.subtracting(identityColumns).isDisjoint(with: primaryKeyColumns) else { return nil }
        guard let statements = try? hostGenerator(schemaName: pluginDriver == nil ? savedSchemaName : schemaName) else {
            return nil
        }
        return StoredRowRead(
            operations: operations, databaseType: databaseType, columnTypeNames: columnTypeNames, statements: statements
        )
    }

    // A restore names the schema the record was saved against, because the connection may be pointed
    // at another one by the time the rows are asked for back.
    private func hostGenerator(
        schemaName: String? = nil,
        generatedColumns: Set<String>? = nil,
        insertOverridesSystemValue: Bool = false
    ) throws -> SQLStatementGenerator {
        guard PluginManager.shared.editorLanguage(for: databaseType) == .sql else {
            throw DataWriteError.statementGenerationUnavailable(databaseType.rawValue)
        }
        return try SQLStatementGenerator(
            tableName: tableName,
            schemaName: schemaName,
            columns: columns,
            primaryKeyColumns: primaryKeyColumns,
            databaseType: databaseType,
            generatedColumns: generatedColumns ?? self.generatedColumns,
            rowMatchPolicy: rowMatchPolicy,
            columnTypeNames: columnTypeNames,
            insertOverridesSystemValue: insertOverridesSystemValue,
            dialect: PluginManager.shared.sqlDialect(for: databaseType),
            quoteIdentifier: pluginDriver?.quoteIdentifier,
            typedLiteral: pluginDriver?.literal
        )
    }
}

// One key per change, so a row written in two steps reaches the driver as two changes.
struct PluginKeyedChanges {
    let changes: [PluginRowChange]
    let insertedRowData: [Int: [PluginCellValue]]
    let deletedRowIndices: Set<Int>
    let insertedRowIndices: Set<Int>
    // Indexed by key.
    let rowIDs: [RowID]
    private let steps: [RowChange]

    init(
        changes: [RowChange],
        insertedRowData: [RowID: [PluginCellValue]],
        deletedRowIDs: Set<RowID>,
        insertedRowIDs: Set<RowID>,
        defaultColumns: [RowID: Set<Int>] = [:]
    ) {
        let ordered = changes.sorted { $0.sequence < $1.sequence }
        var insertKeys: [RowID: Int] = [:]
        var deleteKeys: [RowID: Int] = [:]
        for (key, change) in ordered.enumerated() {
            switch change.type {
            case .insert: insertKeys[change.rowID] = key
            case .delete: deleteKeys[change.rowID] = key
            case .update: break
            }
        }
        self.steps = ordered
        self.rowIDs = ordered.map(\.rowID)
        self.changes = ordered.enumerated().map { key, change in
            PluginRowChange(change, key: key, defaultColumns: defaultColumns[change.rowID])
        }
        self.insertedRowData = Dictionary(
            uniqueKeysWithValues: insertedRowData.compactMap { rowID, values in
                insertKeys[rowID].map { ($0, values) }
            }
        )
        self.deletedRowIndices = Set(deletedRowIDs.compactMap { deleteKeys[$0] })
        self.insertedRowIndices = Set(insertedRowIDs.compactMap { insertKeys[$0] })
    }

    func locators(_ byRow: [RowID: String]) -> [Int: String] {
        var keyed: [Int: String] = [:]
        for (index, rowID) in rowIDs.enumerated() {
            keyed[index] = byRow[rowID]
        }
        return keyed
    }

    // Nil when a driver's `rowIndex` names none of these changes.
    func change(forIndex index: Int) -> RowChange? {
        steps.indices.contains(index) ? steps[index] : nil
    }

    func writeKind(ofRowIndex index: Int) -> RowWriteKind? {
        guard let type = change(forIndex: index)?.type else { return nil }
        switch type {
        case .insert: return .insert
        case .update: return .update
        case .delete: return .delete
        }
    }
}

private extension SQLUnfilteredWrite {
    var kind: RowWriteKind {
        switch self {
        case .update: return .update
        case .delete: return .delete
        }
    }

    var reason: String {
        switch self {
        case .update:
            return String(localized: "The driver wrote an UPDATE with no WHERE clause, which would change every row.")
        case .delete:
            return String(localized: "The driver wrote a DELETE with no WHERE clause, which would remove every row.")
        }
    }
}

private extension PluginRowChange {
    init(_ change: RowChange, key: Int, defaultColumns: Set<Int>?) {
        self.init(
            rowIndex: key,
            type: {
                switch change.type {
                case .insert: return .insert
                case .update: return .update
                case .delete: return .delete
                }
            }(),
            cellChanges: change.cellChanges.map {
                ($0.columnIndex, $0.columnName, $0.oldValue, $0.newValue)
            },
            originalRow: change.originalRow
        )
        absentColumns = Self.absentColumns(after: change)
        expressionColumns = Self.expressionColumns(of: change)
        valueTypes = change.valueTypes.isEmpty ? nil : change.valueTypes
        self.defaultColumns = change.type == .delete || defaultColumns?.isEmpty != false ? nil : defaultColumns
    }

    static func expressionColumns(of change: RowChange) -> Set<Int>? {
        let marked: Set<Int>
        switch change.type {
        case .update:
            marked = Set(change.cellChanges.filter(\.newIsExpression).map(\.columnIndex))
        case .insert:
            marked = change.expressionColumns.union(change.cellChanges.filter(\.newIsExpression).map(\.columnIndex))
        case .delete:
            return nil
        }
        return marked.isEmpty ? nil : marked
    }

    // The fields the row has none of once the change is written: the ones an update removes, or
    // the ones a new row leaves out. Nil when there are none, which is every engine but a
    // document store.
    static func absentColumns(after change: RowChange) -> Set<Int>? {
        let absent: Set<Int>
        switch change.type {
        case .update:
            absent = Set(change.cellChanges.filter(\.newIsAbsent).map(\.columnIndex))
        case .insert:
            absent = change.absentColumns
        case .delete:
            return nil
        }
        return absent.isEmpty ? nil : absent
    }
}
