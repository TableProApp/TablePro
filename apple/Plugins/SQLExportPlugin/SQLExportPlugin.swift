//
//  SQLExportPlugin.swift
//  SQLExportPlugin
//

import Combine
import Foundation
import os
import TableProPluginKit

nonisolated final class SQLExportPlugin: ObservableObject, ExportFormatPlugin, SettablePlugin, @unchecked Sendable {
    static let pluginName = "SQL Export"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Export data to SQL format"
    static let formatId = "sql"
    static let formatDisplayName = "SQL"
    static let defaultFileExtension = "sql"
    static let iconName = "text.page"
    static let excludedDatabaseTypeIds = ["MongoDB", "Redis"]

    static let perTableOptionColumns: [PluginExportOptionColumn] = [
        PluginExportOptionColumn(id: "structure", label: String(localized: "Structure", bundle: .main), width: 56),
        // The DROP statement, left untranslated: the catalog's "Drop" is the verb that deletes a table.
        PluginExportOptionColumn(id: "drop", label: "Drop", width: 44),
        PluginExportOptionColumn(id: "data", label: String(localized: "Data", bundle: .main), width: 44)
    ]

    static let supportedObjectKinds: [PluginExportObjectKind] = [
        .userType, .sequence, .table, .foreignTable, .view, .materializedView,
        .routine, .trigger, .event, .grant
    ]

    // A routine has no rows, and a grant is a statement rather than an object with a definition to
    // drop, so those columns are blank slots for those kinds. The positions never move, because
    // `optionValues` stays aligned with the full column list for every kind.
    static func supportsOption(columnId: String, for kind: PluginExportObjectKind) -> Bool {
        switch columnId {
        case "data": return kind.carriesRows
        case "drop": return kind != .grant
        default: return true
        }
    }

    typealias Settings = SQLExportOptions
    static let settingsStorageId = "sql"

    // A nonisolated class cannot hold an @Published property, so the change is announced by hand.
    var settings = SQLExportOptions() {
        willSet { objectWillChange.send() }
        didSet { saveSettings() }
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "SQLExportPlugin")

    required init() { loadSettings() }

    func defaultTableOptionValues() -> [Bool] {
        [true, true, true]
    }

    func isTableExportable(optionValues: [Bool]) -> Bool {
        optionValues.contains(true)
    }

    func readsRows(optionValues: [Bool], kind: PluginExportObjectKind) -> Bool {
        kind.carriesRows && (optionValues.count <= 2 || optionValues[2])
    }

    var currentFileExtension: String {
        settings.compressWithGzip ? "sql.gz" : "sql"
    }

    private func ddlRewriter(
        for dataSource: any PluginExportDataSource,
        options: SQLExportOptions
    ) -> SQLExportDDLRewriter {
        SQLExportDDLRewriter(
            dialect: SqlDialect.from(databaseTypeId: dataSource.databaseTypeId),
            excludesAutoIncrementValue: options.excludeAutoIncrementValue,
            excludesDefiner: options.excludeDefiner)
    }

    func resetSettingsToDefaults() {
        settings = SQLExportOptions()
    }

    func export(
        tables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        destination: URL,
        progress: PluginExportProgress
    ) async throws -> ExportFormatResult {
        // Read once: every window shares this plugin, and a cap re-read per table could start at 1 MiB and end unbounded.
        let options = settings
        let run = ExportRun(
            options: options,
            groupReads: groupReads(for: tables, dataSource: dataSource, progress: progress),
            containers: .forDatabaseType(dataSource.databaseTypeId))
        var statementTally = SQLExportStatementTally()

        var readScope = await SQLExportReadScope.open(on: dataSource, for: tables)
        let writer: SQLExportFileWriter
        do {
            writer = try SQLExportFileWriter(
                destination: destination,
                splitSizeMegabytes: options.splitSizeMegabytes,
                sessionDeclaration: .forDatabaseType(
                    dataSource.databaseTypeId,
                    readTimeZone: readScope.readTimeZone,
                    readsWithANSIQuotes: readScope.readsWithANSIQuotes,
                    literalsEscapeBackslash: Self.literalsEscapeBackslash(of: dataSource)),
                compressesWithGzip: options.compressWithGzip
            )
        } catch {
            await readScope.close(on: dataSource)
            throw error
        }
        var committed = false
        defer {
            if !committed { writer.rollback() }
        }

        if dataSource.databaseTypeId == "ClickHouse" {
            run.serverVersion = try? await dataSource.execute(query: "SELECT version()").rows.first?.first?.asText
        }

        // Set only once the snapshot began: a COMMIT after a refused BEGIN would commit a transaction the session held.
        var openSnapshot: SQLExportSnapshot?

        do {
            if options.consistentSnapshot {
                let snapshot = SQLExportSnapshot(dialect: SqlDialect.from(databaseTypeId: dataSource.databaseTypeId))
                try await snapshot.begin(on: dataSource)
                openSnapshot = snapshot
            }
            let rowObjects = tables.filter { $0.kind.carriesRows }
            let definitionObjects = tables.filter { !$0.kind.carriesRows }

            try writeHeader(to: writer, dataSource: dataSource)
            let columnsByTable = try await prefetchColumns(tables: rowObjects, progress: progress, run: run)
            let fkMap = try await prefetchForeignKeys(tables: rowObjects, progress: progress, run: run)
            let parents = try await prefetchTableInheritance(
                tables: rowObjects, dataSource: dataSource, progress: progress, run: run)
            try await prefetchSequences(tables: rowObjects, progress: progress, run: run)
            let sortedTables = topologicallySort(
                rowObjects, fkMap: fkMap, parents: parents,
                foreignKeysFollowRows: !dataSource.tableDDLIncludesForeignKeys, run: run)
            noteContainerSpan(of: tables, run: run)
            try writeDependencyCycleNote(to: writer, run: run)
            try writeSequenceCycleNote(to: writer, run: run)
            try await prefetchDefinitions(
                sortedTables: sortedTables, definitionObjects: definitionObjects, columnsByTable: columnsByTable,
                dataSource: dataSource, progress: progress, run: run)
            // A table the dump does not create gets none of its rows, indexes, keys or sequences either.
            let createdRowObjects = rowObjects.filter { !isSkipped($0, run: run) }
            let writtenTables = sortedTables.filter { !isSkipped($0, run: run) }

            try writeDropPhase(
                sortedTables: sortedTables, definitionObjects: definitionObjects,
                dataSource: dataSource, to: writer, run: run)
            try await writeObjectCreatePhase(
                objects: definitionObjects, kinds: [.userType, .sequence],
                dataSource: dataSource, to: writer, progress: progress, run: run)
            try await writeDependentTypesAndSequences(
                tables: createdRowObjects, dataSource: dataSource, to: writer, run: run)
            try await writeCreatePhase(
                sortedTables: sortedTables, dataSource: dataSource, to: writer, progress: progress, run: run)
            statementTally = try await writeDataPhase(
                sortedTables: writtenTables, columnsByTable: columnsByTable,
                dataSource: dataSource, to: writer, progress: progress, run: run)
            let finishing = FinishingSteps(
                progress: progress,
                total: finishingStepCount(sortedTables: writtenTables, definitionObjects: definitionObjects))
            // Routines before the indexes and triggers after them, as Oracle Data Pump and pg_dump order them: an
            // expression index can call a routine, and a schema DDL trigger would fire on every CREATE INDEX.
            try await writeObjectCreatePhase(
                objects: definitionObjects,
                kinds: Self.definitionKindsBeforeIndexes,
                dataSource: dataSource, to: writer, progress: progress, run: run, finishing: finishing)
            try await writeFinalizationPhase(
                sortedTables: writtenTables, definitionObjects: definitionObjects, fkMap: fkMap,
                columnsByTable: columnsByTable, dataSource: dataSource, to: writer, progress: progress, run: run,
                finishing: finishing)
            try await writeObjectCreatePhase(
                objects: definitionObjects,
                kinds: Self.definitionKindsAfterIndexes,
                dataSource: dataSource, to: writer, progress: progress, run: run, finishing: finishing)
            // PostgreSQL needs a materialized view's unique index for `REFRESH ... CONCURRENTLY`; it is not in `sortedTables`.
            if try await writeIndexPhase(
                objects: definitionObjects.filter { $0.kind == .materializedView },
                dataSource: dataSource, to: writer, progress: progress, run: run, finishing: finishing) {
                try writer.write("\n")
            }
            try await writeGrantPhase(
                objects: definitionObjects, dataSource: dataSource, to: writer, run: run, finishing: finishing)

            await openSnapshot?.end(on: dataSource)
            openSnapshot = nil
            await readScope.close(on: dataSource)
            // The publication point: a Stop during any phase above, the grant phase included, must not replace the file.
            try progress.checkCancellation()
            let writtenParts = try writer.commit { try progress.checkCancellation() }
            committed = true
            if writer.didSplit, let first = writtenParts.first, let last = writtenParts.last {
                run.metadataWarnings.append(String(
                    format: String(localized: """
                        The dump was written as %1$lld numbered parts, %2$@ through %3$@. Restore \
                        them in order.
                        """),
                    Int64(writtenParts.count),
                    first.lastPathComponent,
                    last.lastPathComponent))
            }
        } catch {
            await openSnapshot?.end(on: dataSource)
            await readScope.close(on: dataSource)
            throw error
        }

        progress.finalizeTable()

        var warnings: [String] = []
        if !run.ddlFailures.isEmpty {
            let failedTables = run.ddlFailures.joined(separator: ", ")
            warnings.append(String(
                format: String(localized: "Could not fetch table structure for: %@"), failedTables))
        }
        if !run.dependentObjectFailures.isEmpty {
            warnings.append(String(
                format: String(localized: """
                    Could not fetch the types and sequences needed by: %@. A CREATE TABLE that \
                    names one of them will not restore.
                    """),
                run.dependentObjectFailures.joined(separator: ", ")))
        }
        if !run.indexFailures.isEmpty {
            warnings.append(String(
                format: String(localized: "Could not fetch indexes for: %@"),
                run.indexFailures.joined(separator: ", ")))
        }
        if !run.commentFailures.isEmpty {
            warnings.append(String(
                format: String(localized: "Could not fetch comments for: %@"),
                run.commentFailures.joined(separator: ", ")))
        }
        if !run.commandLines.isEmpty {
            warnings.append(String(
                format: String(localized: "Left out, because SQL*Plus would run a line of their text as a command: %@"),
                run.commandLines.joined(separator: ", ")))
        }
        if let oversized = Self.oversizedRowWarning(tally: statementTally) {
            warnings.append(oversized)
        }
        if let unrepresentable = Self.unrepresentableValueWarning(tally: statementTally) {
            warnings.append(unrepresentable)
        }
        warnings.append(contentsOf: run.metadataWarnings)
        return ExportFormatResult(warnings: warnings, notes: Self.statementSizeNotes(tally: statementTally))
    }

    // Dameng's driver doubles a backslash while it does not know its session's rule, so its own literals are asked.
    private static func literalsEscapeBackslash(of dataSource: any PluginExportDataSource) -> Bool {
        guard dataSource.databaseTypeId == "Dameng" else {
            return dataSource.lexicalFeatures.contains(.backslashEscapesInSingleQuotes)
        }
        return dataSource.escapeStringLiteral("\\") != "\\"
    }

    private static let definitionKindsBeforeIndexes: [PluginExportObjectKind] = [.view, .materializedView, .routine]
    private static let definitionKindsAfterIndexes: [PluginExportObjectKind] = [.trigger, .event]

    // What one export records. Every window and scene shares the plugin, so none of it lives on the instance.
    private enum DescendantRows {
        case all
        case these([PluginExportTable])
    }

    private final class ExportRun {
        let options: SQLExportOptions
        let groupReads: SQLExportGroupReads
        let containers: SQLExportContainerPolicy
        var ddlFailures: [String] = []
        // Apart from ddlFailures, whose summary says "table structure": these tables lost only their indexes.
        var indexFailures: [String] = []
        // Apart for the same reason: the definition came back and only its comments were lost.
        var commentFailures: [String] = []
        // One entry per table. PostgreSQL 17.11 with SELECT revoked on pg_enum still returns the CREATE TABLE,
        // and the restore then stops at `type "order_status" does not exist`.
        var dependentObjectFailures: [String] = []
        // Readable, but not written: the engine's client would run a line of each as a command.
        var commandLines: [String] = []
        var metadataWarnings: [String] = []
        // Kept in the export tree's order, the only one left once no parent-first order exists.
        var tablesUnorderedByCycle: [String] = []
        // One ticked and also used by a table's column is reached twice, and a second CREATE fails the restore.
        var emittedSequences: Set<PluginExportSpelling.ObjectKey> = []
        // By node identifier, the sequences each table with Structure or Data takes values from.
        var tableSequences: [String: Result<[PluginSequenceInfo], any Error>] = [:]
        // A chosen sequence as its listing reads it, where the source says more than its DDL text.
        var chosenSequences: [PluginExportSpelling.ObjectKey: PluginSequenceInfo] = [:]
        var tablesUnorderedBySequenceCycle: [String] = []
        var emittedTypes: Set<PluginExportSpelling.ObjectKey> = []
        var exportedContainers: Set<[UInt8]> = []
        var exportSpansContainers: Bool { exportedContainers.count > 1 }
        // By node identifier, the descendants whose rows a table's read leaves out, since their own INSERTs carry them.
        var excludedDescendants: [String: DescendantRows] = [:]
        // Read for ClickHouse alone, whose exact spelling of a float depends on it.
        var serverVersion: String?
        // Read before any DROP is written, so an object whose definition cannot be read is neither dropped nor created.
        var definitions: [DefinitionKey: Result<String, any Error>] = [:]
        var skippedTables: [PluginExportTable] = []
        private let containerNames = SortNames()
        private var tableNames: [[UInt8]: SortNames] = [:]

        init(options: SQLExportOptions, groupReads: SQLExportGroupReads, containers: SQLExportContainerPolicy) {
            self.options = options
            self.groupReads = groupReads
            self.containers = containers
        }

        func hasEmitted(_ key: PluginExportSpelling.ObjectKey, kind: PluginExportObjectKind) -> Bool {
            switch kind {
            case .sequence: return emittedSequences.contains(key)
            case .userType: return emittedTypes.contains(key)
            default: return false
            }
        }

        func noteEmitted(_ key: PluginExportSpelling.ObjectKey, kind: PluginExportObjectKind) {
            switch kind {
            case .sequence: emittedSequences.insert(key)
            case .userType: emittedTypes.insert(key)
            default: break
            }
        }

        func note(_ error: any Error, on name: String, in failures: ReferenceWritableKeyPath<ExportRun, [String]>) {
            guard case .notForScript? = error as? PluginObjectSourceError else {
                self[keyPath: failures].append(name)
                return
            }
            if !commandLines.contains(name) { commandLines.append(name) }
        }

        func noteDependentObjectFailure(_ sanitizedTableName: String) {
            guard !dependentObjectFailures.contains(sanitizedTableName) else { return }
            dependentObjectFailures.append(sanitizedTableName)
        }

        func node(for table: PluginExportTable) -> ForeignKeyTopologicalSort.Table {
            node(named: table.name, in: table.containerName)
        }

        // The key as the sort reads it: the parent it names, in the referencing table's container when it names none.
        func sortKey(_ key: PluginForeignKeyInfo, from table: PluginExportTable) -> PluginForeignKeyInfo {
            let parent = node(named: key.referencedTable, in: key.referencedSchema ?? table.containerName)
            return PluginForeignKeyInfo(
                name: key.name,
                column: key.column,
                referencedTable: parent.name,
                referencedColumn: key.referencedColumn,
                referencedDatabase: key.referencedDatabase,
                referencedSchema: key.referencedSchema == nil ? nil : parent.schema ?? "",
                onDelete: key.onDelete,
                onUpdate: key.onUpdate
            )
        }

        func inheritanceNode(_ table: ForeignKeyTopologicalSort.Table) -> ForeignKeyTopologicalSort.Table {
            node(named: table.name, in: table.schema)
        }

        private func node(named name: String, in container: String?) -> ForeignKeyTopologicalSort.Table {
            let container = container ?? ""
            let key = PluginExportSpelling.key(container)
            let names = tableNames[key] ?? SortNames()
            tableNames[key] = names
            return ForeignKeyTopologicalSort.Table(name: names.name(name), schema: containerNames.name(container))
        }
    }

    private struct DefinitionKey: Hashable {
        let kind: PluginExportObjectKind
        let tableType: String
        let group: [UInt8]
        let name: [UInt8]
        let identity: [UInt8]?
        let parent: [UInt8]?

        init(_ object: PluginExportTable) {
            kind = object.kind
            tableType = object.tableType
            group = PluginExportSpelling.key(object.databaseName)
            name = PluginExportSpelling.key(object.name)
            identity = object.identity.map(PluginExportSpelling.key)
            parent = object.parentTable.map(PluginExportSpelling.key)
        }
    }

    // ForeignKeyTopologicalSort keys a table by a String, which equates names the server keeps apart (NFC and NFD
    // spellings), so a later spelling of a name already seen gets a name of its own. It also joins schema and table
    // with a period, so a period inside either is replaced: `"a.b".c` and `a."b.c"` would be one node.
    private final class SortNames {
        private var spellings: [String: [[UInt8]]] = [:]

        func name(_ name: String) -> String {
            let bytes = PluginExportSpelling.key(name)
            var known = spellings[name, default: []]
            let index = known.firstIndex(of: bytes) ?? known.count
            if index == known.count {
                known.append(bytes)
                spellings[name] = known
            }
            let periodFree = name.replacingOccurrences(of: "\u{1}", with: "\u{1}\u{1}", options: .literal)
                .replacingOccurrences(of: ".", with: "\u{1}p", options: .literal)
            return index == 0 ? periodFree : "\(periodFree)\u{0}\(index)"
        }
    }

    // Each kind counted over the objects its phase reads, with the filters those phases use.
    private func groupReads(
        for tables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        progress: PluginExportProgress
    ) -> SQLExportGroupReads {
        let structure = tables.filter { optionValue($0, at: 0) }
        return SQLExportGroupReads(
            dataSource: dataSource,
            progress: progress,
            tables: structure.filter { $0.kind.carriesRows },
            commentedObjects: structure.filter { Self.commentedKinds.contains($0.kind) },
            indexedObjects: structure.filter { $0.kind.carriesRows || $0.kind == .materializedView },
            everyObject: tables,
            sequenceReaders: tables.filter { $0.kind.carriesRows && (optionValue($0, at: 0) || optionValue($0, at: 2)) })
    }

    // The phases after the rows read none, so they move the status instead: iOS expires a background task that stalls.
    private final class FinishingSteps {
        private let progress: PluginExportProgress
        private let total: Int
        private var done = 0

        init(progress: PluginExportProgress, total: Int) {
            self.progress = progress
            self.total = total
        }

        func advance() {
            done += 1
            progress.setStatus(String(
                format: String(localized: "Writing definitions: %1$lld of %2$lld"), Int64(done), Int64(total)))
        }
    }

    // One step per object the index, definition and grant phases below fetch, with the filters those loops use.
    private func finishingStepCount(sortedTables: [PluginExportTable], definitionObjects: [PluginExportTable]) -> Int {
        let afterRows = Set(Self.definitionKindsBeforeIndexes + Self.definitionKindsAfterIndexes)
        let wanted = definitionObjects.filter { optionValue($0, at: 0) }
        return sortedTables.filter { optionValue($0, at: 0) }.count
            + wanted.filter { afterRows.contains($0.kind) || $0.kind == .grant }.count
            + wanted.filter { $0.kind == .materializedView }.count
    }

    // The size a byte limit should be judged against, in the same binary units the limit's own menu
    // names, so a statement that hit a 1 MB limit reads as 1 MB rather than 1.05 MB.
    private static func formatted(bytes: Int) -> String {
        let formatter = ByteCountFormatter()
        formatter.countStyle = .binary
        formatter.allowedUnits = [.useBytes, .useKB, .useMB, .useGB]
        return formatter.string(fromByteCount: Int64(bytes))
    }

    private static func statementSizeNotes(tally: SQLExportStatementTally) -> [String] {
        guard tally.largestStatementBytes > 0 else { return [] }
        let template = tally.largestStatementRows == 1
            ? String(localized: "Largest INSERT written: %1$@ (1 row).")
            : String(localized: "Largest INSERT written: %1$@ (%2$lld rows).")
        return [String(
            format: template,
            formatted(bytes: tally.largestStatementBytes),
            Int64(tally.largestStatementRows))]
    }

    // Named rather than left to the restore, because no single-statement form of such a value
    // exists on this engine: the dump carries the closest thing there is and says so.
    private static func unrepresentableValueWarning(tally: SQLExportStatementTally) -> String? {
        guard tally.unrepresentableValues > 0 else { return nil }
        let ceiling = formatted(bytes: SQLExportBinaryLiteral.oracleLiteralByteCeiling)
        let template = tally.unrepresentableValues == 1
            ? String(localized: """
                1 binary value is larger than the %1$@ this engine allows in one statement, so its \
                INSERT may not restore.
                """)
            : String(localized: """
                %2$lld binary values are larger than the %1$@ this engine allows in one statement, \
                so their INSERTs may not restore.
                """)
        return String(format: template, ceiling, Int64(tally.unrepresentableValues))
    }

    // The limit comes off the tally rather than the settings, so a second window moving the setting
    // mid-export cannot make this name a size this export never ran under.
    private static func oversizedRowWarning(tally: SQLExportStatementTally) -> String? {
        guard tally.oversizedRowCount > 0, tally.limitBytes > 0 else { return nil }
        let template = tally.oversizedRowCount == 1
            ? String(localized: "1 row does not fit a %1$@ INSERT on its own, so its statement passes that size.")
            : String(localized: "%2$lld rows do not fit a %1$@ INSERT on their own, so their statements pass that size.")
        return String(
            format: template,
            formatted(bytes: tally.limitBytes),
            Int64(tally.oversizedRowCount))
    }

    private func writeHeader(
        to writer: SQLExportFileWriter,
        dataSource: any PluginExportDataSource
    ) throws {
        let dateFormatter = ISO8601DateFormatter()
        try writer.write("-- TablePro SQL Export\n")
        try writer.write("-- Generated: \(dateFormatter.string(from: Date()))\n")
        try writer.write("-- Database Type: \(dataSource.databaseTypeId)\n\n")
        // A comment, since no other client reads the command.
        if Self.isOracle(dataSource) {
            try writer.write("-- In SQL*Plus, run SET DEFINE OFF first, with NLS_LANG set to .AL32UTF8.\n\n")
        }
    }

    private func prefetchForeignKeys(
        tables: [PluginExportTable],
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> [String: [PluginForeignKeyInfo]] {
        var foreignKeys: [String: [PluginForeignKeyInfo]] = [:]
        var anyReadFailed = false
        for table in tables {
            do {
                foreignKeys[run.node(for: table).identifier] = try await run.groupReads.foreignKeys(for: table)
            } catch {
                try Self.rethrowIfCancelled(error, progress: progress)
                Self.logger.warning("Failed to fetch foreign keys: \(error.localizedDescription)")
                anyReadFailed = true
            }
        }
        if anyReadFailed {
            run.metadataWarnings.append(String(localized:
                "Could not fetch foreign keys, so foreign key constraints may be missing from the export."))
        }
        return foreignKeys
    }

    // Each table's parents, keyed by node identifier. A read that fails leaves the order to the foreign keys and reads
    // every table whole, so a child created before its parent fails the restore; the summary says so.
    private func prefetchTableInheritance(
        tables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> [String: Set<String>] {
        var inheritance: [String: PluginTableInheritance] = [:]
        var anyReadFailed = false
        // By the container's bytes: two schemas whose names differ only in Unicode form are two reads.
        var byContainer: [[UInt8]: [PluginExportTable]] = [:]
        var containers: [(key: [UInt8], name: String)] = []
        for table in tables {
            let key = PluginExportSpelling.key(table.databaseName)
            if byContainer[key] == nil { containers.append((key, table.databaseName)) }
            byContainer[key, default: []].append(table)
        }
        for container in containers {
            do {
                let answer = try await dataSource.fetchAllTableInheritance(databaseName: container.name)
                guard !answer.isEmpty else { continue }
                // By the name's bytes, as the server keeps two names apart that differ only in Unicode form.
                let byName = Dictionary(
                    answer.map { (PluginExportSpelling.key($0.key), $0.value) }, uniquingKeysWith: { first, _ in first }
                )
                for table in byContainer[container.key] ?? [] {
                    guard let entry = byName[PluginExportSpelling.key(table.name)] else { continue }
                    inheritance[run.node(for: table).identifier] = entry
                }
            } catch {
                try Self.rethrowIfCancelled(error, progress: progress)
                Self.logger.warning("Failed to fetch table inheritance: \(error.localizedDescription)")
                anyReadFailed = true
            }
        }
        if anyReadFailed {
            run.metadataWarnings.append(String(localized:
                "Could not read which tables inherit from others, so a child table may be created before its parent."))
        }
        // Each table whose rows a read returns gets them written once: by itself when the dump writes it, else by the
        // deepest written table above it (the first by name among several), whose read keeps them. Every other read
        // leaves them out.
        var withRows: [String: PluginExportTable] = [:]
        for table in tables where optionValue(table, at: 2) && table.kind.carriesRows {
            withRows[run.node(for: table).identifier] = table
        }
        var named: [String: ForeignKeyTopologicalSort.Table] = [:]
        let below = inheritance.mapValues { entry in
            Set(entry.descendants.map { table in
                let identifier = run.inheritanceNode(table).identifier
                named[identifier] = table
                return identifier
            })
        }
        let readers = below.filter { withRows[$0.key] != nil && !$0.value.isEmpty }
        func writer(of descendant: String) -> String? {
            if withRows[descendant] != nil { return descendant }
            let above = readers.filter { $0.value.contains(descendant) }.map { $0.key }
            let deepest = above.filter { candidate in !above.contains { below[candidate]?.contains($0) == true } }
            return deepest.min()
        }
        for (identifier, descendants) in readers {
            let leftOut = descendants.filter { writer(of: $0) != identifier }
            guard !leftOut.isEmpty else { continue }
            run.excludedDescendants[identifier] = leftOut == descendants
                ? .all
                : .these(leftOut.sorted().compactMap { descendant in
                    withRows[descendant] ?? named[descendant].map { table in
                        PluginExportTable(
                            name: table.name, databaseName: table.schema ?? "", tableType: "table",
                            schema: table.schema, kind: .table
                        )
                    }
                })
        }
        // Only a CREATE names its parents: a child whose structure the dump leaves out keeps the foreign key order,
        // which rows loaded into existing tables need.
        var parents: [String: Set<String>] = [:]
        for table in tables where optionValue(table, at: 0) {
            let identifier = run.node(for: table).identifier
            guard let entry = inheritance[identifier] else { continue }
            parents[identifier] = Set(entry.parents.map { run.inheritanceNode($0).identifier })
        }
        return parents
    }

    private func prefetchColumns(
        tables: [PluginExportTable],
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> [String: [PluginColumnInfo]] {
        var columns: [String: [PluginColumnInfo]] = [:]
        var anyReadFailed = false
        for table in tables {
            do {
                columns[run.node(for: table).identifier] = try await run.groupReads.columns(for: table)
            } catch {
                try Self.rethrowIfCancelled(error, progress: progress)
                Self.logger.warning("Failed to fetch columns: \(error.localizedDescription)")
                anyReadFailed = true
            }
        }
        if anyReadFailed {
            run.metadataWarnings.append(String(localized:
                "Could not fetch column metadata, so identity and generated columns may not round-trip correctly."))
        }
        return columns
    }

    private static func rethrowIfCancelled(_ error: Error, progress: PluginExportProgress) throws {
        if error is CancellationError || error is PluginExportCancellationError { throw error }
        try progress.checkCancellation()
    }

    // A table whose CREATE leaves its foreign keys out gets them after every row, so on such an engine only a table
    // loaded into the target as data alone needs its parents first. Its keys are kept where they cost nothing, and
    // dropped from the order when they would hide an identity sequence's owner behind its reader.
    private func topologicallySort(
        _ tables: [PluginExportTable],
        fkMap: [String: [PluginForeignKeyInfo]],
        parents: [String: Set<String>],
        foreignKeysFollowRows: Bool,
        run: ExportRun
    ) -> [PluginExportTable] {
        let byIdentifier = Dictionary(
            tables.map { (run.node(for: $0).identifier, $0) },
            uniquingKeysWith: { first, _ in first })
        var sortKeys: [String: [PluginForeignKeyInfo]] = [:]
        var enforcedKeys: [String: [PluginForeignKeyInfo]] = [:]
        var sequenceKeys: [String: [PluginForeignKeyInfo]] = [:]
        let created = Set(tables.filter { optionValue($0, at: 0) }.map(Self.tableKey))
        for table in tables {
            let identifier = run.node(for: table).identifier
            sortKeys[identifier] = fkMap[identifier]?.map { run.sortKey($0, from: table) }
            if !foreignKeysFollowRows || !optionValue(table, at: 0) {
                enforcedKeys[identifier] = sortKeys[identifier]
            }
            let owners = identityOwners(readBy: table, created: created, run: run)
            if !owners.isEmpty { sequenceKeys[identifier] = owners }
        }
        let nodes = tables.map { run.node(for: $0) }
        let foreignKeyOrdering = ForeignKeyTopologicalSort.order(nodes, foreignKeysByTable: sortKeys)
        func names(_ unordered: [ForeignKeyTopologicalSort.Table]) -> [String] {
            unordered.compactMap { byIdentifier[$0.identifier] }.map {
                ForeignKeyTopologicalSort.Table(name: $0.name, schema: $0.containerName).identifier
            }
        }
        run.tablesUnorderedByCycle = names(foreignKeyOrdering.unorderedByCycle)
        var ordering = foreignKeyOrdering
        if !sequenceKeys.isEmpty {
            let merged = ForeignKeyTopologicalSort.order(
                nodes, foreignKeysByTable: sortKeys.merging(sequenceKeys) { $0 + $1 })
            if merged.unorderedByCycle.isEmpty {
                ordering = merged
            } else {
                ordering = ForeignKeyTopologicalSort.order(
                    nodes, foreignKeysByTable: enforcedKeys.merging(sequenceKeys) { $0 + $1 })
                let enforcedCycle = Set(ForeignKeyTopologicalSort.order(nodes, foreignKeysByTable: enforcedKeys)
                    .unorderedByCycle.map(\.identifier))
                run.tablesUnorderedBySequenceCycle = names(
                    ordering.unorderedByCycle.filter { !enforcedCycle.contains($0.identifier) })
            }
        }
        return Self.placingParentsFirst(
            ordering.tables.compactMap { byIdentifier[$0.identifier] },
            parents: { parents[run.node(for: $0).identifier] ?? [] },
            identifier: { run.node(for: $0).identifier }
        )
    }

    // A child's CREATE names its parents, so it waits for every parent the export holds, even inside a foreign key cycle
    // that keeps listed order. Otherwise each table keeps its place.
    static func placingParentsFirst(
        _ tables: [PluginExportTable],
        parents: (PluginExportTable) -> Set<String>,
        identifier: (PluginExportTable) -> String
    ) -> [PluginExportTable] {
        let exported = Set(tables.map(identifier))
        var placed: Set<String> = []
        var pending = tables
        var ordered: [PluginExportTable] = []
        while !pending.isEmpty {
            let ready = pending.firstIndex { table in
                parents(table).allSatisfy { $0 == identifier(table) || !exported.contains($0) || placed.contains($0) }
            }
            // Inheritance has no cycle, so this only guards a malformed answer.
            guard let ready else { return ordered + pending }
            let table = pending.remove(at: ready)
            placed.insert(identifier(table))
            ordered.append(table)
        }
        return ordered
    }

    // Read before the sort, which places a table after the owner of an identity sequence its default reads.
    private func prefetchSequences(
        tables: [PluginExportTable],
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws {
        for table in tables where optionValue(table, at: 0) || optionValue(table, at: 2) {
            let identifier = run.node(for: table).identifier
            do {
                run.tableSequences[identifier] = .success(try await run.groupReads.dependentSequences(for: table))
            } catch {
                try Self.rethrowIfCancelled(error, progress: progress)
                Self.logger.warning("Failed to fetch dependent sequences for table \(table.name): \(error)")
                run.tableSequences[identifier] = .failure(error)
            }
        }
    }

    // An identity sequence exists once its owner's DDL ran, so a table whose default reads one is created after it.
    private func identityOwners(
        readBy table: PluginExportTable,
        created: Set<PluginExportSpelling.ObjectKey>,
        run: ExportRun
    ) -> [PluginForeignKeyInfo] {
        guard optionValue(table, at: 0),
              case .success(let sequences)? = run.tableSequences[run.node(for: table).identifier] else { return [] }
        return sequences.compactMap { sequence in
            guard let owner = identityOwner(of: sequence, readBy: table), created.contains(owner),
                  owner != Self.tableKey(table) else { return nil }
            let key = PluginForeignKeyInfo(
                name: "", column: "", referencedTable: sequence.ownedByTable ?? "", referencedColumn: "",
                referencedDatabase: nil, referencedSchema: sequence.schema ?? table.containerName
            )
            return run.sortKey(key, from: table)
        }
    }

    private func identityOwner(of sequence: PluginSequenceInfo, readBy table: PluginExportTable) -> PluginExportSpelling.ObjectKey? {
        guard sequence.isIdentity, let owner = sequence.ownedByTable else { return nil }
        return PluginExportSpelling.ObjectKey(group: sequence.schema ?? table.containerName ?? "", name: owner)
    }

    private static func tableKey(_ table: PluginExportTable) -> PluginExportSpelling.ObjectKey {
        PluginExportSpelling.ObjectKey(group: table.containerName ?? "", name: table.name)
    }

    private func writeSequenceCycleNote(to writer: SQLExportFileWriter, run: ExportRun) throws {
        guard !run.tablesUnorderedBySequenceCycle.isEmpty else { return }
        let names = run.tablesUnorderedBySequenceCycle.joined(separator: ", ")
        run.metadataWarnings.append(String(
            format: String(localized: """
                Defaults of %@ read each other's identity sequences, so one of their CREATE TABLE statements \
                will not restore. They are written in the order they were listed.
                """),
            names))
        let note = "-- Warning: \(PluginExportUtilities.sanitizeForSQLComment(names)) read each other's identity sequences.\n"
            + "-- No order creates each sequence before its reader, so they are written in the order they were listed.\n\n"
        try writer.write(note)
    }

    // States what the file is, not a remedy: foreignKeyDisableStatements is nil on SQL Server, Oracle, Snowflake and DuckDB.
    private func writeDependencyCycleNote(to writer: SQLExportFileWriter, run: ExportRun) throws {
        guard !run.tablesUnorderedByCycle.isEmpty else { return }
        let names = run.tablesUnorderedByCycle.joined(separator: ", ")
        run.metadataWarnings.append(String(
            format: String(localized: """
                Foreign keys between %@ reference each other, so no order puts every parent before \
                its children. Those tables are written in the order they were listed, and the dump \
                cannot be restored while foreign keys are enforced.
                """),
            names))
        let note = "-- Warning: \(PluginExportUtilities.sanitizeForSQLComment(names)) reference each other.\n"
            + "-- No parent-first order exists, so they are written in the order they were listed.\n\n"
        try writer.write(note)
    }

    private static let createdKinds: Set<PluginExportObjectKind> =
        [.userType, .sequence, .view, .materializedView, .routine, .trigger, .event]

    private func prefetchDefinitions(
        sortedTables: [PluginExportTable],
        definitionObjects: [PluginExportTable],
        columnsByTable: [String: [PluginColumnInfo]],
        dataSource: any PluginExportDataSource,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws {
        let rewriter = ddlRewriter(for: dataSource, options: run.options)
        let tables = sortedTables.filter { optionValue($0, at: 0) }
        let objects = definitionObjects.filter { Self.createdKinds.contains($0.kind) && optionValue($0, at: 0) }
        let total = Int64(tables.count + objects.count)
        var done: Int64 = 0
        // A read per object can run long, and iOS expires a background task whose status stands still.
        func step() {
            done += 1
            progress.setStatus(String(format: String(localized: "Reading definitions: %1$lld of %2$lld"), done, total))
        }
        for table in tables {
            run.definitions[DefinitionKey(table)] = try await readDefinition(progress: progress) {
                scoped(rewriter.rewrite(try await run.groupReads.tableDDL(for: table)), of: table, dataSource: dataSource, run: run)
            }
            step()
        }
        for object in objects {
            run.definitions[DefinitionKey(object)] = try await readDefinition(progress: progress) {
                scoped(rewriter.rewrite(try await dataSource.fetchObjectDDL(object)), of: object, dataSource: dataSource, run: run)
            }
            step()
        }
        if Self.isOracle(dataSource) {
            for object in sortedTables + definitionObjects {
                let columns = columnsByTable[run.node(for: object).identifier] ?? []
                let names = [object.databaseName, object.name, object.parentTable ?? ""] + columns.map(\.name)
                guard names.contains(where: Self.breaksLine) else { continue }
                run.definitions[DefinitionKey(object)] = .failure(PluginObjectSourceError.notForScript(object.name))
            }
        }
        // A table's DROP takes its triggers with it, so a table whose chosen trigger cannot be read is left out whole,
        // whatever its options.
        for object in definitionObjects where object.kind == .sequence && (optionValue(object, at: 0) || optionValue(object, at: 1)) {
            do {
                if let sequence = try await dataSource.fetchSequence(object) {
                    run.chosenSequences[Self.tableKey(object)] = sequence
                }
            } catch {
                try Self.rethrowIfCancelled(error, progress: progress)
                Self.logger.warning("Failed to read sequence \(object.name): \(error)")
            }
        }
        let unreadableTriggers = objects.filter { $0.kind == .trigger && definitionFailed($0, run: run) }
        for table in sortedTables {
            guard let trigger = unreadableTriggers.first(where: { Self.owns(table, trigger: $0) }) else { continue }
            run.definitions[DefinitionKey(table)] = .failure(SQLExportObjectError.unreadableTrigger(trigger.name))
        }
        run.skippedTables = sortedTables.filter { definitionFailed($0, run: run) }
        try progress.checkCancellation()
        if total > 0 { progress.setStatus("") }
    }

    private static func isOracle(_ dataSource: any PluginExportDataSource) -> Bool {
        dataSource.databaseTypeId == "Oracle"
    }

    // SQL*Plus reads a quoted name by the line too.
    private static func breaksLine(_ text: String) -> Bool {
        text.utf8.contains { $0 == UInt8(ascii: "\n") || $0 == UInt8(ascii: "\r") }
    }

    private static func reason(_ error: any Error) -> String {
        (error as? PluginObjectSourceError)?.errorDescription ?? "\(error)"
    }

    private func readDefinition(
        progress: PluginExportProgress,
        _ read: () async throws -> String
    ) async throws -> Result<String, any Error> {
        try progress.checkCancellation()
        do {
            let ddl = try await read()
            guard !ddl.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
                return .failure(SQLExportObjectError.emptyDefinition)
            }
            return .success(ddl)
        } catch {
            try Self.rethrowIfCancelled(error, progress: progress)
            return .failure(error)
        }
    }

    private func definitionFailed(_ object: PluginExportTable, run: ExportRun) -> Bool {
        guard case .failure? = run.definitions[DefinitionKey(object)] else { return false }
        return true
    }

    private func ownerIsSkipped(_ object: PluginExportTable, run: ExportRun) -> Bool {
        object.kind == .trigger && run.skippedTables.contains { Self.owns($0, trigger: object) }
    }

    // Neither dropped nor written: an object whose definition could not be read, a table left out, and its triggers.
    private func isSkipped(_ object: PluginExportTable, run: ExportRun) -> Bool {
        definitionFailed(object, run: run) || ownerIsSkipped(object, run: run)
    }

    private static func owns(_ table: PluginExportTable, trigger: PluginExportTable) -> Bool {
        guard let parent = trigger.parentTable else { return false }
        return PluginExportSpelling.key(parent) == PluginExportSpelling.key(table.name)
            && PluginExportSpelling.key(trigger.databaseName) == PluginExportSpelling.key(table.databaseName)
    }

    // Reverse creation order, so a dependent drops before what it depends on.
    private func writeDropPhase(
        sortedTables: [PluginExportTable],
        definitionObjects: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        run: ExportRun
    ) throws {
        let afterTables = definitionObjects
            .filter { $0.kind.dumpOrder > PluginExportObjectKind.table.dumpOrder }
            .sorted { $0.kind.dumpOrder > $1.kind.dumpOrder }
        let beforeTables = definitionObjects
            .filter { $0.kind.dumpOrder < PluginExportObjectKind.table.dumpOrder }
            .sorted { $0.kind.dumpOrder > $1.kind.dumpOrder }
        let dropTargets = (afterTables + Array(sortedTables.reversed()) + beforeTables)
            .filter { optionValue($0, at: 1) && $0.kind != .grant && !isSkipped($0, run: run) }
        guard !dropTargets.isEmpty else { return }
        for object in dropTargets {
            guard let statement = dropStatement(for: object, dataSource: dataSource, run: run) else { continue }
            enterContainer(of: object, dataSource: dataSource, in: writer, run: run)
            try writer.write(statement + dataSource.dumpStatementEnd)
        }
        try writer.write("\n")
    }

    // `CASCADE` is not portable: PostgreSQL drops dependent objects with it, SQLite and SQL Server
    // have no such clause and reject the statement, and MySQL parses it and does nothing.
    private func cascadeClause(_ dataSource: any PluginExportDataSource) -> String {
        dataSource.supportsCascadeDrop ? " CASCADE" : ""
    }

    // The engine spells its own DROP where dialects disagree, such as PostgreSQL's `DROP TRIGGER ... ON <table>`.
    private func dropStatement(
        for object: PluginExportTable,
        dataSource: any PluginExportDataSource,
        run: ExportRun
    ) -> String? {
        let ref = qualifiedRef(
            schema: object.databaseName, table: object.name, dataSource: dataSource, run: run)
        if let statement = Self.guardedDropStatement(for: object, ref: ref, databaseTypeId: dataSource.databaseTypeId) {
            return statement
        }
        // CASCADE would take the default of every table that reads it, and an identity's goes only with its column.
        if object.kind == .sequence, Self.hasAnonymousBlocks(dataSource.databaseTypeId) {
            guard run.chosenSequences[Self.tableKey(object)]?.isIdentity != true else { return nil }
            return Self.dropIfUnused("SEQUENCE", ref, databaseTypeId: dataSource.databaseTypeId)
        }
        // A table the dump leaves out may hold a column of this type, which CASCADE would take with its rows.
        if object.kind == .userType, guardsTypes(dataSource, run: run) {
            return Self.dropIfUnused("TYPE", ref, databaseTypeId: dataSource.databaseTypeId)
        }
        if let driverStatement = dataSource.dropStatement(for: object) {
            return dataSource.scriptText(for: driverStatement)
        }
        // Only PostgreSQL has `DROP ROUTINE`, and MySQL, SQL Server, Oracle and DuckDB stop the restore at one.
        guard object.kind != .routine else { return nil }
        let keyword = object.kind.dropKeyword
        guard !keyword.isEmpty else { return nil }
        switch object.kind {
        case .event:
            return "\(keyword) IF EXISTS \(ref);"
        case .trigger:
            return "\(keyword) IF EXISTS \(dataSource.quoteIdentifier(object.name));"
        default:
            return "\(keyword) IF EXISTS \(ref)\(cascadeClause(dataSource));"
        }
    }

    // MySQL's driver names the source database in its DROP, where the CREATE that follows names none; its trigger DROP and
    // SQL Server's stop a first restore for want of IF EXISTS.
    private static func guardedDropStatement(
        for object: PluginExportTable,
        ref: String,
        databaseTypeId: String
    ) -> String? {
        let isMySQL = SqlDialect.from(databaseTypeId: databaseTypeId) == .mysql
        switch object.kind {
        case .trigger where isMySQL || databaseTypeId == "SQL Server":
            return "DROP TRIGGER IF EXISTS \(ref);"
        case .routine where isMySQL:
            guard let kind = PluginRoutineKind(rawValue: object.tableType.lowercased()) else { return nil }
            return "DROP \(kind == .function ? "FUNCTION" : "PROCEDURE") IF EXISTS \(ref);"
        default:
            return nil
        }
    }

    // A type nobody ticked may be used by a table left out of the export, whose column CASCADE would take. So after the
    // exported tables are gone it is replaced only where nothing else holds it, and kept otherwise.
    private func writeDependentTypesAndSequences(
        tables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        run: ExportRun
    ) async throws {
        let statementEnd = dataSource.dumpStatementEnd
        let databaseTypeId = dataSource.databaseTypeId
        let created = Set(tables.filter { optionValue($0, at: 0) }.map(Self.tableKey))

        for table in tables where optionValue(table, at: 0) || optionValue(table, at: 2) {
            let creates = optionValue(table, at: 0)
            switch run.tableSequences[run.node(for: table).identifier] {
            case .success(let sequences)? where creates:
                for seq in sequences {
                    let key = dependentKey(named: seq.name, schema: seq.schema, of: table)
                    guard run.emittedSequences.insert(key).inserted else { continue }
                    // Its owner's DDL creates it under its name, which a CREATE SEQUENCE ahead of it would take.
                    if let owner = identityOwner(of: seq, readBy: table), created.contains(owner) { continue }
                    let ref = dependentRef(named: seq.name, schema: seq.schema, dataSource: dataSource)
                    if optionValue(table, at: 1) {
                        let drop = Self.dropIfUnused("SEQUENCE", ref, databaseTypeId: databaseTypeId)
                            ?? "DROP SEQUENCE IF EXISTS \(ref)\(cascadeClause(dataSource));"
                        try writer.write(drop + statementEnd)
                    }
                    let create = Self.sequenceCreation(seq.ddl, ref: ref, position: seq.position, dataSource: dataSource)
                    try writer.write("\(create)\(statementEnd)\n")
                }
            case .failure(let error)?:
                let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(table.name)
                if creates {
                    run.noteDependentObjectFailure(sanitizedName)
                } else {
                    // Data alone creates nothing, but the sequences it would have settled stay where the target has them.
                    run.metadataWarnings.append(String(
                        format: String(localized: """
                            Could not read the sequences %@ reads, so they may stay behind its restored keys.
                            """),
                        sanitizedName))
                }
                let warning = "Warning: failed to fetch dependent sequences for \(sanitizedName): \(error)"
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n\n")
            default:
                break
            }
            guard creates else { continue }

            do {
                let enumTypes = try await run.groupReads.dependentTypes(for: table)
                for enumType in enumTypes {
                    let key = dependentKey(named: enumType.name, schema: enumType.schema, of: table)
                    guard run.emittedTypes.insert(key).inserted else { continue }
                    let ref = dependentRef(named: enumType.name, schema: enumType.schema, dataSource: dataSource)
                    if optionValue(table, at: 1),
                       let drop = Self.dropIfUnused("TYPE", ref, databaseTypeId: databaseTypeId) {
                        try writer.write(drop + statementEnd)
                    }
                    let quotedLabels = enumType.labels.map { "'\(dataSource.escapeStringLiteral($0))'" }
                    let definition = "\(ref) AS ENUM (\(quotedLabels.joined(separator: ", ")))"
                    let create = Self.createTypeIfMissing(definition, databaseTypeId: databaseTypeId)
                    try writer.write("\(create)\(statementEnd)\n")
                }
            } catch {
                let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(table.name)
                run.noteDependentObjectFailure(sanitizedName)
                Self.logger.warning("Failed to fetch dependent types for table \(table.name): \(error)")
                let warning = "Warning: failed to fetch dependent types for \(sanitizedName): \(error)"
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n\n")
            }
        }
    }

    // A chosen type is then replaced only where nothing holds it, as an unticked one always is.
    private func guardsTypes(_ dataSource: any PluginExportDataSource, run: ExportRun) -> Bool {
        dataSource.supportsCascadeDrop && !run.skippedTables.isEmpty
    }

    private static func terminated(_ statement: String) -> String {
        let trimmed = statement.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.hasSuffix(";") ? trimmed : trimmed + ";"
    }

    private static func dropIfUnused(_ kind: String, _ ref: String, databaseTypeId: String) -> String? {
        guard hasAnonymousBlocks(databaseTypeId) else { return nil }
        return anonymousBlock("DROP \(kind) IF EXISTS \(ref);", ignoring: "dependent_objects_still_exist")
    }

    // One block, so a CREATE that finds the sequence there already moves nothing: the last step settles where it stands.
    // Its lines stay apart, since a definition can end in a comment.
    private static func sequenceCreation(
        _ ddl: String,
        ref: String,
        position: PluginSequencePosition?,
        dataSource: any PluginExportDataSource
    ) -> String {
        let setval = position.map {
            "pg_catalog.setval('\(dataSource.escapeStringLiteral(ref))', \($0.lastValue), \($0.isCalled))"
        }
        guard hasAnonymousBlocks(dataSource.databaseTypeId) else {
            return setval.map { terminated(ddl) + "\nSELECT \($0);" } ?? ddl
        }
        let body = terminated(ddl) + (setval.map { "\nPERFORM \($0);" } ?? "")
        // A table or view of the name raises the same error, and leaves the dump with no sequence to settle.
        let relkind = "(SELECT c.relkind FROM pg_catalog.pg_class c "
            + "WHERE c.oid OPERATOR(pg_catalog.=) '\(dataSource.escapeStringLiteral(ref))'::pg_catalog.regclass)"
        let handler = "EXCEPTION WHEN duplicate_table THEN\n"
            + "IF \(relkind) OPERATOR(pg_catalog.<>) 'S' THEN RAISE; END IF;"
        let tag = dollarTag(for: body + handler)
        return "DO \(tag) BEGIN\n\(body)\n\(handler)\nEND \(tag);"
    }

    // PostgreSQL has no CREATE TYPE IF NOT EXISTS.
    private static func createTypeIfMissing(_ definition: String, databaseTypeId: String) -> String {
        if hasAnonymousBlocks(databaseTypeId) {
            return anonymousBlock("CREATE TYPE \(definition);", ignoring: "duplicate_object")
        }
        return databaseTypeId == "CockroachDB" ? "CREATE TYPE IF NOT EXISTS \(definition);" : "CREATE TYPE \(definition);"
    }

    // Redshift has no DO, and CockroachDB only since 24.1.
    private static func hasAnonymousBlocks(_ databaseTypeId: String) -> Bool {
        SqlDialect.from(databaseTypeId: databaseTypeId) == .postgres
            && databaseTypeId != "CockroachDB" && databaseTypeId != "Redshift"
    }

    private static func anonymousBlock(_ statement: String, ignoring condition: String) -> String {
        let tag = dollarTag(for: statement)
        return "DO \(tag) BEGIN \(statement) EXCEPTION WHEN \(condition) THEN NULL; END \(tag);"
    }

    private static func dollarTag(for body: String) -> String {
        var tag = "$tablepro$"
        var suffix = 0
        while body.range(of: tag, options: .literal) != nil {
            suffix += 1
            tag = "$tablepro\(suffix)$"
        }
        return tag
    }

    private func dependentKey(
        named name: String,
        schema: String?,
        of table: PluginExportTable
    ) -> PluginExportSpelling.ObjectKey {
        PluginExportSpelling.ObjectKey(group: schema ?? table.containerName ?? "", name: name)
    }

    // A source that names no schema wrote a definition that names none either.
    private func dependentRef(
        named name: String,
        schema: String?,
        dataSource: any PluginExportDataSource
    ) -> String {
        let quotedName = dataSource.quoteIdentifier(name)
        guard let schema, !schema.isEmpty else { return quotedName }
        return "\(dataSource.quoteIdentifier(schema)).\(quotedName)"
    }

    // A driver names what it couldn't read in comments after the statement.
    static func splittingWarnings(from ddl: String) -> (statement: String, warnings: [String]) {
        var lines = ddl.components(separatedBy: "\n")
        var warnings: [String] = []
        while lines.count > 1, let last = lines.last, last.hasPrefix("-- Warning: ") {
            warnings.insert(lines.removeLast(), at: 0)
        }
        return (lines.joined(separator: "\n"), warnings)
    }

    private func writeCreatePhase(
        sortedTables: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws {
        for (index, table) in sortedTables.enumerated() where optionValue(table, at: 0) || isSkipped(table, run: run) {
            try progress.checkCancellation()
            progress.setCurrentTable(table.qualifiedName, index: index + 1)
            let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(table.name)
            try writer.write("-- --------------------------------------------------------\n")
            try writer.write("-- Table: \(sanitizedName)\n")
            try writer.write("-- --------------------------------------------------------\n\n")
            do {
                let ddl = try (run.definitions[DefinitionKey(table)] ?? .failure(SQLExportObjectError.emptyDefinition)).get()
                enterContainer(of: table, dataSource: dataSource, in: writer, run: run)
                let parts = Self.splittingWarnings(from: ddl)
                try writer.write(dataSource.scriptText(for: parts.statement) + dataSource.dumpStatementEnd)
                if !parts.warnings.isEmpty {
                    try writer.write(parts.warnings.joined(separator: "\n") + "\n")
                    run.metadataWarnings.append(String(
                        format: String(localized: """
                            The login can't read all of %@, so the dump creates it without some parts. A comment under \
                            its CREATE TABLE names them.
                            """),
                        table.qualifiedName))
                }
                try writer.write("\n")
            } catch {
                run.note(error, on: sanitizedName, in: \.ddlFailures)
                let ddlWarning = "Warning: failed to fetch DDL for table \(sanitizedName): \(Self.reason(error))"
                Self.logger.warning("Failed to fetch DDL for table \(sanitizedName): \(error)")
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(ddlWarning))\n\n")
                continue
            }
            try await writeComments(for: table, dataSource: dataSource, to: writer, run: run)
        }
    }

    // The kinds whose `CREATE` this dump writes as the object the driver's `COMMENT` keyword names.
    // A routine, trigger, sequence or type is skipped rather than asked, so a dump of one costs no
    // round trip.
    // A foreign table is left out for a harder reason: the dump writes `CREATE TABLE` for it, so
    // PostgreSQL's own `COMMENT ON FOREIGN TABLE` fails the restore with `"f_orders" is not a
    // foreign table`. Measured on PostgreSQL 17.11. Add it back once a foreign table's `CREATE` is
    // its own.
    private static let commentedKinds: Set<PluginExportObjectKind> = [
        .table, .view, .materializedView
    ]

    // Right after the object's own CREATE, as pg_dump writes them. Never for an object whose CREATE was not written:
    // that COMMENT fails the restore.
    private func writeComments(
        for object: PluginExportTable,
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        run: ExportRun
    ) async throws {
        guard Self.commentedKinds.contains(object.kind) else { return }
        let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(object.name)
        do {
            let statements = try await run.groupReads.commentDDL(for: object)
            guard !statements.isEmpty else { return }
            for statement in statements {
                try writer.write(dataSource.scriptText(for: statement) + dataSource.dumpStatementEnd)
            }
            try writer.write("\n")
        } catch {
            run.commentFailures.append(sanitizedName)
            Self.logger.warning("Failed to fetch comments for \(sanitizedName): \(error)")
            let warning = "Warning: failed to fetch comments for \(sanitizedName): \(error)"
            try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n\n")
        }
    }

    // Dump order within the group creates a view before one that selects from it; an unreadable object is noted, not fatal.
    private func writeObjectCreatePhase(
        objects: [PluginExportTable],
        kinds: [PluginExportObjectKind],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun,
        finishing: FinishingSteps? = nil
    ) async throws {
        let wanted = Set(kinds)
        // MySQL and MariaDB refuse a view that calls a function not created yet, and check no routine body on creation.
        let routinesFirst = SqlDialect.from(databaseTypeId: dataSource.databaseTypeId) == .mysql
        func rank(_ kind: PluginExportObjectKind) -> Int {
            routinesFirst && kind == .routine ? PluginExportObjectKind.view.dumpOrder * 2 - 1 : kind.dumpOrder * 2
        }
        let targets = objects
            .filter { wanted.contains($0.kind) && optionValue($0, at: 0) }
            .sorted { (rank($0.kind), $0.name) < (rank($1.kind), $1.name) }
        guard !targets.isEmpty else { return }

        for object in targets {
            try progress.checkCancellation()
            finishing?.advance()
            let key = PluginExportSpelling.ObjectKey(group: object.containerName ?? "", name: object.name)
            guard !run.hasEmitted(key, kind: object.kind) else { continue }
            // A readable trigger of a table left out goes with it; an unreadable one still gets its warning.
            if ownerIsSkipped(object, run: run), !definitionFailed(object, run: run) { continue }
            let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(object.name)
            let label = objectCommentLabel(for: object.kind)
            try writer.write("-- --------------------------------------------------------\n")
            try writer.write("-- \(label): \(sanitizedName)\n")
            try writer.write("-- --------------------------------------------------------\n\n")
            do {
                var ddl = try (run.definitions[DefinitionKey(object)] ?? .failure(SQLExportObjectError.emptyDefinition)).get()
                if object.kind == .userType, guardsTypes(dataSource, run: run),
                   Self.hasAnonymousBlocks(dataSource.databaseTypeId) {
                    ddl = Self.anonymousBlock(Self.terminated(ddl), ignoring: "duplicate_object")
                }
                // Its DROP spares one a table left out still reads, so the CREATE may find it there.
                if object.kind == .sequence, run.chosenSequences[key]?.isIdentity != true {
                    let ref = qualifiedRef(schema: object.databaseName, table: object.name, dataSource: dataSource, run: run)
                    ddl = Self.sequenceCreation(
                        ddl, ref: ref, position: run.chosenSequences[key]?.position, dataSource: dataSource)
                }
                enterContainer(of: object, dataSource: dataSource, in: writer, run: run)
                let scope = try await creationScope(for: object, dataSource: dataSource, to: writer, run: run)
                try writer.write(creationScript(ddl: ddl, scope: scope, dataSource: dataSource))
                run.noteEmitted(key, kind: object.kind)
                try writer.write("\n")
            } catch {
                run.note(error, on: sanitizedName, in: \.ddlFailures)
                Self.logger.warning("Failed to fetch DDL for \(sanitizedName): \(error)")
                let warning = "Warning: failed to fetch definition for \(label.lowercased()) \(sanitizedName): \(Self.reason(error))"
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n\n")
                continue
            }
            try await writeComments(for: object, dataSource: dataSource, to: writer, run: run)
        }
    }

    private func scoped(
        _ definition: String,
        of object: PluginExportTable,
        dataSource: any PluginExportDataSource,
        run: ExportRun
    ) -> String {
        run.containers.definition(
            definition,
            of: object,
            spansContainers: run.exportSpansContainers,
            quoteIdentifier: dataSource.quoteIdentifier)
    }

    // The kinds a server stores the creating session's settings with, such as MySQL's `sql_mode`.
    private static let creationScopedKinds: Set<PluginExportObjectKind> = [.routine, .trigger, .event]

    // An unreadable scope is noted in the file and still lets the definition be written.
    private func creationScope(
        for object: PluginExportTable,
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        run: ExportRun
    ) async throws -> PluginStatementScope? {
        guard Self.creationScopedKinds.contains(object.kind) else { return nil }
        do {
            return try await dataSource.fetchCreationScope(object)
        } catch {
            let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(object.name)
            Self.logger.warning("Failed to fetch the creation settings for \(sanitizedName): \(error)")
            run.metadataWarnings.append(String(
                format: String(localized: "Could not read the settings %@ was created with, so it restores under the dump's SQL mode."),
                object.name))
            let warning = "Warning: failed to fetch the creation settings for \(sanitizedName): \(error)"
            try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n")
            return nil
        }
    }

    // One string, so the writer cannot rotate between the settings and the definition they apply to.
    private func creationScript(
        ddl: String,
        scope: PluginStatementScope?,
        dataSource: any PluginExportDataSource
    ) -> String {
        let statements = (scope?.opening ?? []) + [ddl] + (scope?.closing ?? [])
        return statements
            .map { dataSource.scriptText(for: $0) + dataSource.dumpStatementEnd }
            .joined()
    }

    // Grants come last, because every object they name has to exist first.
    private func writeGrantPhase(
        objects: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        run: ExportRun,
        finishing: FinishingSteps
    ) async throws {
        let principals = objects
            .filter { $0.kind == .grant && optionValue($0, at: 0) }
            .sorted { $0.name < $1.name }
        guard !principals.isEmpty else { return }

        try writer.write("-- --------------------------------------------------------\n")
        try writer.write("-- Privileges\n")
        try writer.write("-- --------------------------------------------------------\n\n")

        for principal in principals {
            finishing.advance()
            do {
                let statements = try await dataSource.fetchGrantStatements(
                    principal: principal.name, host: principal.identity)
                guard !statements.isEmpty else { continue }
                if Self.isOracle(dataSource), statements.contains(where: Self.breaksLine) {
                    throw PluginObjectSourceError.notForScript(principal.name)
                }
                for statement in statements {
                    try writer.write(dataSource.scriptText(for: statement) + dataSource.dumpStatementEnd)
                }
            } catch {
                let sanitized = PluginExportUtilities.sanitizeForSQLComment(principal.name)
                run.note(error, on: sanitized, in: \.ddlFailures)
                Self.logger.warning("Failed to fetch grants for \(sanitized): \(error)")
                let warning = "Warning: failed to fetch privileges for \(sanitized): \(Self.reason(error))"
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n")
            }
        }
        try writer.write("\n")
    }

    private func objectCommentLabel(for kind: PluginExportObjectKind) -> String {
        switch kind {
        case .view: return "View"
        case .materializedView: return "Materialized view"
        case .routine: return "Routine"
        case .trigger: return "Trigger"
        case .event: return "Event"
        case .sequence: return "Sequence"
        case .userType: return "Type"
        case .foreignTable: return "Foreign table"
        case .grant: return "Privileges"
        default: return "Table"
        }
    }

    private func writeDataPhase(
        sortedTables: [PluginExportTable],
        columnsByTable: [String: [PluginColumnInfo]],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> SQLExportStatementTally {
        var tally = SQLExportStatementTally()
        for table in sortedTables where optionValue(table, at: 2) && table.kind.carriesRows {
            try progress.checkCancellation()
            tally.merge(try await writeTableData(
                table: table,
                columnInfo: columnsByTable[run.node(for: table).identifier] ?? [],
                dataSource: dataSource,
                to: writer,
                progress: progress,
                run: run))
        }
        return tally
    }

    private func writeFinalizationPhase(
        sortedTables: [PluginExportTable],
        definitionObjects: [PluginExportTable],
        fkMap: [String: [PluginForeignKeyInfo]],
        columnsByTable: [String: [PluginColumnInfo]],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun,
        finishing: FinishingSteps
    ) async throws {
        var emittedAnything = false
        // `setval` and `pg_get_serial_sequence` are PostgreSQL's own; any other engine reads them as a syntax error.
        // Before the index phase, which can force row-level security: MAX over rows a policy hides would set it low.
        if SqlDialect.from(databaseTypeId: dataSource.databaseTypeId) == .postgres {
            var settled: Set<SequenceReader> = []
            if Self.hasAnonymousBlocks(dataSource.databaseTypeId) {
                for sequence in sequencesToSettle(tables: sortedTables, definitionObjects: definitionObjects, run: run) {
                    try writer.write(Self.settlingBlock(sequence, dataSource: dataSource) + dataSource.dumpStatementEnd)
                    settled.formUnion(sequence.readers)
                    emittedAnything = true
                }
            }
            for table in sortedTables where optionValue(table, at: 2) && table.kind.carriesRows {
                let columns = columnsByTable[run.node(for: table).identifier] ?? []
                for column in columns where column.isIdentity {
                    let reader = SequenceReader(schema: table.containerName ?? "", table: table.name, column: column.name)
                    guard !settled.contains(reader) else { continue }
                    let setval = renderIdentitySetval(
                        table: table, columnName: column.name, dataSource: dataSource, run: run)
                    try writer.write(setval + dataSource.dumpStatementEnd)
                    emittedAnything = true
                }
            }
        }
        if try await writeIndexPhase(
            objects: sortedTables, dataSource: dataSource, to: writer, progress: progress, run: run, finishing: finishing
        ) {
            emittedAnything = true
        }
        // Only for DDL that leaves foreign keys out (PostgreSQL, Oracle): MySQL and SQL Server reject a duplicate one.
        if !dataSource.tableDDLIncludesForeignKeys {
            for table in sortedTables where optionValue(table, at: 0) {
                let fks = fkMap[run.node(for: table).identifier] ?? []
                guard !fks.isEmpty else { continue }
                if let statements = try await foreignKeyStatements(of: table, dataSource: dataSource, progress: progress, run: run) {
                    for statement in statements {
                        let scopedStatement = scoped(statement, of: table, dataSource: dataSource, run: run)
                        try writer.write(dataSource.scriptText(for: scopedStatement) + dataSource.dumpStatementEnd)
                        emittedAnything = true
                    }
                    continue
                }
                let grouped = groupForeignKeysByConstraint(fks)
                for group in grouped {
                    let alter = renderAddConstraintFK(table: table, group: group, dataSource: dataSource, run: run)
                    try writer.write(alter + dataSource.dumpStatementEnd)
                    emittedAnything = true
                }
            }
        }

        if emittedAnything {
            try writer.write("\n")
        }
    }

    private func foreignKeyStatements(
        of table: PluginExportTable,
        dataSource: any PluginExportDataSource,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> [String]? {
        do {
            return try await dataSource.fetchForeignKeyDDL(table: table.name, databaseName: table.databaseName)
        } catch {
            try Self.rethrowIfCancelled(error, progress: progress)
            Self.logger.warning("Failed to fetch foreign keys: \(error.localizedDescription)")
            let warning = String(localized:
                "Could not fetch foreign keys, so foreign key constraints may be missing from the export.")
            if !run.metadataWarnings.contains(warning) { run.metadataWarnings.append(warning) }
            return []
        }
    }

    // After the rows, as every engine's own dump tool does, so the bulk load does not maintain the index.
    @discardableResult
    private func writeIndexPhase(
        objects: [PluginExportTable],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun,
        finishing: FinishingSteps
    ) async throws -> Bool {
        var emittedAnything = false
        for object in objects where optionValue(object, at: 0) {
            try progress.checkCancellation()
            finishing.advance()
            let sanitizedName = PluginExportUtilities.sanitizeForSQLComment(object.name)
            do {
                let statements = try await run.groupReads.indexDDL(for: object)
                guard !statements.isEmpty else { continue }
                enterContainer(of: object, dataSource: dataSource, in: writer, run: run)
                for statement in statements {
                    let scopedStatement = scoped(statement, of: object, dataSource: dataSource, run: run)
                    try writer.write(dataSource.scriptText(for: scopedStatement) + dataSource.dumpStatementEnd)
                    emittedAnything = true
                }
            } catch {
                run.note(error, on: sanitizedName, in: \.indexFailures)
                Self.logger.warning("Failed to fetch indexes for \(sanitizedName): \(error)")
                let warning = "Warning: failed to fetch indexes for \(sanitizedName): \(Self.reason(error))"
                try writer.write("-- \(PluginExportUtilities.sanitizeForSQLComment(warning))\n")
                emittedAnything = true
            }
        }
        return emittedAnything
    }

    private struct SequenceReader: Hashable {
        let schema: String
        let table: String
        let column: String

        // A server keeps apart names Swift's String equates, so a reader is matched by its bytes.
        static func == (lhs: SequenceReader, rhs: SequenceReader) -> Bool {
            lhs.schema.utf8.elementsEqual(rhs.schema.utf8) && lhs.table.utf8.elementsEqual(rhs.table.utf8)
                && lhs.column.utf8.elementsEqual(rhs.column.utf8)
        }

        func hash(into hasher: inout Hasher) {
            hasher.combine(Array(schema.utf8))
            hasher.combine(Array(table.utf8))
            hasher.combine(Array(column.utf8))
        }
    }

    private struct SettledSequence {
        let schema: String
        let name: String
        // An identity is found through its column on the target, which may have renamed it.
        let owner: (table: String, column: String)?
        let position: PluginSequencePosition?
        var readers: [SequenceReader]
        // One the dump creates or keeps; another, which only a Data-alone table reads, counts once the target ties it.
        var isWritten: Bool
    }

    // Every sequence a written table or a chosen object names, with the columns whose rows the dump loads.
    private func sequencesToSettle(
        tables: [PluginExportTable],
        definitionObjects: [PluginExportTable],
        run: ExportRun
    ) -> [SettledSequence] {
        var order: [PluginExportSpelling.ObjectKey] = []
        var settled: [PluginExportSpelling.ObjectKey: SettledSequence] = [:]
        func note(_ sequence: PluginSequenceInfo, group: String, readers: [SequenceReader], isWritten: Bool) {
            let key = PluginExportSpelling.ObjectKey(group: sequence.schema ?? group, name: sequence.name)
            if settled[key] == nil {
                order.append(key)
                let owner = sequence.isIdentity
                    ? sequence.ownedByTable.flatMap { table in sequence.ownedByColumn.map { (table: table, column: $0) } }
                    : nil
                settled[key] = SettledSequence(
                    schema: sequence.schema ?? group, name: sequence.name, owner: owner, position: sequence.position,
                    readers: [], isWritten: false
                )
            }
            settled[key]?.readers.append(contentsOf: readers)
            if isWritten { settled[key]?.isWritten = true }
        }
        for table in tables where table.kind.carriesRows && (optionValue(table, at: 0) || optionValue(table, at: 2)) {
            guard case .success(let sequences)? = run.tableSequences[run.node(for: table).identifier] else { continue }
            let group = table.containerName ?? ""
            for sequence in sequences {
                let readers = optionValue(table, at: 2)
                    ? sequence.readingColumns.map { SequenceReader(schema: group, table: table.name, column: $0) }
                    : []
                note(sequence, group: group, readers: readers, isWritten: optionValue(table, at: 0))
            }
        }
        for object in definitionObjects where object.kind == .sequence && optionValue(object, at: 0) {
            guard let sequence = run.chosenSequences[Self.tableKey(object)] else { continue }
            note(sequence, group: object.containerName ?? "", readers: [], isWritten: true)
        }
        // One the source could not place and no loaded row reads has nothing to settle.
        return order.compactMap { settled[$0] }.filter { $0.position != nil || !$0.readers.isEmpty }
    }

    // After the rows, the furthest in the sequence's direction of where the target stands, where the source stood and
    // past every loaded key of a column the target ties to it; on a tie, where the source stood. A column is tied by its
    // identity or a default that depends on the sequence. Only an identity's keys, or those of a default that is the
    // sequence's nextval alone, are counted, so a computed key never is. An inheritance child's
    // rows are its own; a partitioned table's sit in its partitions. A cycling sequence keeps the position its creation
    // set. The path is pg_catalog alone for the block, so regclass prints every name qualified and no user function
    // shadows. Bounds go in as bigint, which an integer key compares with on its own index.
    private static func settlingBlock(_ sequence: SettledSequence, dataSource: any PluginExportDataSource) -> String {
        func literal(_ text: String) -> String { "'\(dataSource.escapeStringLiteral(text))'" }
        let byName = "SELECT c.oid INTO tp_seq FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace "
            + "WHERE n.nspname = \(literal(sequence.schema)) AND c.relname = \(literal(sequence.name)) AND c.relkind = 'S';"
        var body: [String] = [
            "DECLARE",
            "  tp_saved pg_catalog.text := pg_catalog.current_setting('search_path');",
            "  tp_seq pg_catalog.oid;",
            "  tp_owner pg_catalog.oid;",
            "  tp_table pg_catalog.oid;",
            "  tp_kind pg_catalog.\"char\";",
            "  tp_increment pg_catalog.numeric;",
            "  tp_min pg_catalog.numeric;",
            "  tp_max pg_catalog.numeric;",
            "  tp_cycles pg_catalog.bool;",
            "  tp_last pg_catalog.numeric;",
            "  tp_called pg_catalog.bool;",
            "  tp_next pg_catalog.numeric;",
            "  tp_key pg_catalog.numeric;",
            "  tp_edge pg_catalog.numeric;",
            "  tp_tied pg_catalog.bool := \(sequence.isWritten);",
            "  tp_moved pg_catalog.bool := false;",
            "  tp_identity pg_catalog.bool;",
            "  tp_reads pg_catalog.bool;",
            "  tp_counts pg_catalog.bool;",
            "  tp_schema pg_catalog.text;",
            "  tp_relation pg_catalog.text;",
            "  tp_column pg_catalog.text;",
            "BEGIN",
            "  PERFORM pg_catalog.set_config('search_path', 'pg_catalog', true);"
        ]
        if let owner = sequence.owner {
            body += [
                "  SELECT c.oid INTO tp_owner FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace",
                "    WHERE n.nspname = \(literal(sequence.schema)) AND c.relname = \(literal(owner.table));",
                "  IF tp_owner IS NULL THEN",
                "    \(byName)",
                "  ELSE",
                "    SELECT d.objid INTO tp_seq FROM pg_depend d",
                "      JOIN pg_attribute a ON a.attrelid = d.refobjid AND a.attnum = d.refobjsubid",
                "      JOIN pg_class k ON k.oid = d.objid",
                "      WHERE d.classid = 'pg_class'::regclass AND d.refclassid = 'pg_class'::regclass",
                "        AND d.refobjid = tp_owner AND a.attname = \(literal(owner.column))",
                "        AND d.deptype IN ('a', 'i') AND k.relkind = 'S';",
                "  END IF;"
            ]
        } else {
            body.append("  \(byName)")
        }
        body += [
            "  IF tp_seq IS NOT NULL THEN",
            "    IF current_setting('server_version_num')::int >= 100000 THEN",
            "      EXECUTE 'SELECT seqincrement, seqmin, seqmax, seqcycle FROM pg_sequence WHERE seqrelid = $1'",
            "        INTO tp_increment, tp_min, tp_max, tp_cycles USING tp_seq;",
            "    ELSE",
            "      EXECUTE format('SELECT increment_by, min_value, max_value, is_cycled FROM %s', tp_seq::regclass)",
            "        INTO tp_increment, tp_min, tp_max, tp_cycles;",
            "    END IF;",
            "    IF NOT tp_cycles THEN",
            "      EXECUTE format('SELECT last_value, is_called FROM %s', tp_seq::regclass) INTO tp_last, tp_called;",
            "      tp_next := CASE WHEN tp_called THEN tp_last + tp_increment ELSE tp_last END;"
        ]
        if !sequence.readers.isEmpty {
            let values = sequence.readers
                .map { "(\(literal($0.schema)), \(literal($0.table)), \(literal($0.column)))" }
                .joined(separator: ", ")
            body += [
                "      FOR tp_schema, tp_relation, tp_column IN SELECT * FROM (VALUES \(values)) AS r LOOP",
                "        tp_table := NULL;",
                "        SELECT c.oid, c.relkind INTO tp_table, tp_kind FROM pg_class c JOIN pg_namespace n",
                "          ON n.oid = c.relnamespace WHERE n.nspname = tp_schema AND c.relname = tp_relation;",
                "        tp_identity := false; tp_reads := false; tp_counts := false;",
                "        IF tp_table IS NOT NULL THEN",
                "          SELECT EXISTS (SELECT 1 FROM pg_depend d",
                "                WHERE d.classid = 'pg_class'::regclass AND d.objid = tp_seq",
                "                  AND d.refclassid = 'pg_class'::regclass AND d.refobjid = a.attrelid",
                "                  AND d.refobjsubid = a.attnum AND d.deptype = 'i'),",
                "              EXISTS (SELECT 1 FROM pg_attrdef ad JOIN pg_depend d ON d.objid = ad.oid",
                "                WHERE ad.adrelid = a.attrelid AND ad.adnum = a.attnum",
                "                  AND d.classid = 'pg_attrdef'::regclass AND d.refclassid = 'pg_class'::regclass",
                "                  AND d.refobjid = tp_seq),",
                "              t.typcategory = 'N' AND EXISTS (SELECT 1 FROM pg_attrdef ad",
                "                WHERE ad.adrelid = a.attrelid AND ad.adnum = a.attnum",
                "                  AND pg_get_expr(ad.adbin, ad.adrelid)",
                "                    = 'nextval(''' || replace(tp_seq::regclass::text, '''', '''''') || '''::regclass)')",
                "            INTO tp_identity, tp_reads, tp_counts",
                "            FROM pg_attribute a JOIN pg_type t ON t.oid = a.atttypid",
                "            WHERE a.attrelid = tp_table AND a.attname = tp_column AND NOT a.attisdropped;",
                "        END IF;",
                "        IF tp_identity OR tp_reads THEN",
                "          tp_tied := true;",
                "        END IF;",
                "        IF tp_identity OR tp_counts THEN",
                "          EXECUTE format('SELECT %s(%I)::numeric FROM %s%s WHERE %I BETWEEN $1 AND $2',",
                "              CASE WHEN tp_increment > 0 THEN 'max' ELSE 'min' END, tp_column,",
                "              CASE WHEN tp_kind = 'p' THEN '' ELSE 'ONLY ' END, tp_table::regclass, tp_column)",
                "            INTO tp_key USING tp_min::pg_catalog.int8, tp_max::pg_catalog.int8;",
                "          IF tp_key IS NOT NULL AND (tp_edge IS NULL",
                "              OR (tp_increment > 0 AND tp_key > tp_edge) OR (tp_increment < 0 AND tp_key < tp_edge)) THEN",
                "            tp_edge := tp_key;",
                "          END IF;",
                "        END IF;",
                "      END LOOP;"
            ]
        }
        if let position = sequence.position {
            let next = position.isCalled ? "\(position.lastValue) + tp_increment" : "\(position.lastValue)"
            body += [
                "      tp_key := \(next);",
                "      IF tp_tied AND \(position.lastValue) BETWEEN tp_min AND tp_max",
                "          AND ((tp_increment > 0 AND tp_key >= tp_next) OR (tp_increment < 0 AND tp_key <= tp_next)) THEN",
                "        tp_last := \(position.lastValue); tp_called := \(position.isCalled); tp_next := tp_key; tp_moved := true;",
                "      END IF;"
            ]
        }
        if !sequence.readers.isEmpty {
            body += [
                "      IF tp_edge IS NOT NULL",
                "          AND ((tp_increment > 0 AND tp_edge >= tp_next) OR (tp_increment < 0 AND tp_edge <= tp_next)) THEN",
                "        tp_last := tp_edge; tp_called := true; tp_moved := true;",
                "      END IF;"
            ]
        }
        body += [
            "      IF tp_moved THEN",
            "        PERFORM setval(tp_seq::regclass, tp_last::bigint, tp_called);",
            "      END IF;",
            "    END IF;",
            "  END IF;",
            "  PERFORM set_config('search_path', tp_saved, true);",
            "END"
        ]
        let text = body.joined(separator: "\n")
        let tag = dollarTag(for: text)
        return "DO \(tag)\n\(text)\n\(tag);"
    }

    private func renderIdentitySetval(
        table: PluginExportTable,
        columnName: String,
        dataSource: any PluginExportDataSource,
        run: ExportRun
    ) -> String {
        let tableRef = qualifiedRef(
            schema: table.databaseName, table: table.name, dataSource: dataSource, run: run)
        let columnRef = dataSource.quoteIdentifier(columnName)
        let tableLiteral = dataSource.escapeStringLiteral(tableRef)
        let columnLiteral = dataSource.escapeStringLiteral(columnName)
        // The table DDL replays the sequence's own START, INCREMENT and bounds. The next value follows the last one the
        // table's rows hold in the sequence's direction, or is its START when they hold none. Rows an inheritance child
        // holds are its own, with an identity of their own; a partitioned table's rows all sit in its partitions. A
        // value past the bounds, which only a BY DEFAULT column can hold, never came from the sequence. Operators are
        // named in pg_catalog, since the restore runs on whatever path the target session has, and the table is
        // aliased, or one named `s` would hide the sequence's row.
        let relation = "'\(tableLiteral)'::pg_catalog.regclass"
        let sequence = "pg_catalog.pg_get_serial_sequence('\(tableLiteral)', '\(columnLiteral)')::pg_catalog.regclass"
        let ownRows = "(r.tableoid OPERATOR(pg_catalog.=) \(relation) OR (SELECT k.relkind FROM pg_catalog.pg_class k "
            + "WHERE k.oid OPERATOR(pg_catalog.=) \(relation)) OPERATOR(pg_catalog.=) 'p')"
        let inBounds = "r.\(columnRef) OPERATOR(pg_catalog.>=) s.seqmin AND r.\(columnRef) OPERATOR(pg_catalog.<=) s.seqmax"
        func edge(_ aggregate: String) -> String {
            "(SELECT pg_catalog.\(aggregate)(r.\(columnRef)) FROM \(tableRef) AS r WHERE \(ownRows) AND \(inBounds))"
        }
        return "SELECT pg_catalog.setval(s.seqrelid, COALESCE(e.edge, s.seqstart), e.edge IS NOT NULL) "
            + "FROM pg_catalog.pg_sequence s CROSS JOIN LATERAL (SELECT CASE WHEN s.seqincrement OPERATOR(pg_catalog.>) 0 "
            + "THEN \(edge("max")) ELSE \(edge("min")) END AS edge) e "
            + "WHERE s.seqrelid OPERATOR(pg_catalog.=) \(sequence);"
    }

    private func groupForeignKeysByConstraint(
        _ fks: [PluginForeignKeyInfo]
    ) -> [[PluginForeignKeyInfo]] {
        var orderedNames: [[UInt8]] = []
        var groups: [[UInt8]: [PluginForeignKeyInfo]] = [:]
        for fk in fks {
            let name = PluginExportSpelling.key(fk.name)
            if groups[name] == nil {
                orderedNames.append(name)
            }
            groups[name, default: []].append(fk)
        }
        return orderedNames.compactMap { groups[$0] }
    }

    private func noteContainerSpan(of tables: [PluginExportTable], run: ExportRun) {
        run.exportedContainers = Set(tables.map { PluginExportSpelling.key($0.containerName ?? "") })
        guard run.exportSpansContainers else { return }
        let template = run.containers.restoresEveryContainer
            ? String(localized: """
                This export spans %lld databases or schemas. Create them on the target before you restore it.
                """)
            : String(localized: """
                This export spans %lld databases or schemas. Table references are qualified, but \
                CREATE TABLE comes from the server unqualified, so restore it into the matching \
                database or schema.
                """)
        run.metadataWarnings.append(String(format: template, Int64(run.exportedContainers.count)))
    }

    private func enterContainer(
        of object: PluginExportTable,
        dataSource: any PluginExportDataSource,
        in writer: SQLExportFileWriter,
        run: ExportRun
    ) {
        guard let statement = run.containers.entryStatement(
            for: object.databaseName,
            spansContainers: run.exportSpansContainers,
            quoteIdentifier: dataSource.quoteIdentifier
        ) else { return }
        writer.enterContainer("\(statement);\(dataSource.dumpStatementEnd)\n")
    }

    private func qualifiedRef(
        schema: String,
        table: String,
        dataSource: any PluginExportDataSource,
        run: ExportRun
    ) -> String {
        let quotedTable = dataSource.quoteIdentifier(table)
        let names = run.containers.namesContainer(schema, spansContainers: run.exportSpansContainers)
        guard names else { return quotedTable }
        return "\(dataSource.quoteIdentifier(schema)).\(quotedTable)"
    }

    private func renderAddConstraintFK(
        table: PluginExportTable,
        group: [PluginForeignKeyInfo],
        dataSource: any PluginExportDataSource,
        run: ExportRun
    ) -> String {
        let tableRef = qualifiedRef(
            schema: table.databaseName, table: table.name, dataSource: dataSource, run: run)
        let constraintName = dataSource.quoteIdentifier(group[0].name)
        let cols = group.map { dataSource.quoteIdentifier($0.column) }.joined(separator: ", ")
        let refCols = group.map { dataSource.quoteIdentifier($0.referencedColumn) }.joined(separator: ", ")
        let refSchema = (group[0].referencedSchema?.isEmpty == false ? group[0].referencedSchema : nil) ?? table.databaseName
        let refTable = qualifiedRef(
            schema: refSchema, table: group[0].referencedTable, dataSource: dataSource, run: run)
        let onDelete = group[0].onDelete.uppercased()
        let onUpdate = group[0].onUpdate.uppercased()
        var alter = "ALTER TABLE \(tableRef) ADD CONSTRAINT \(constraintName) FOREIGN KEY (\(cols)) REFERENCES \(refTable) (\(refCols))"
        if onDelete != "NO ACTION" { alter += " ON DELETE \(onDelete)" }
        if onUpdate != "NO ACTION" { alter += " ON UPDATE \(onUpdate)" }
        return alter + ";"
    }

    // MARK: - Private

    private func optionValue(_ table: PluginExportTable, at index: Int) -> Bool {
        guard index < table.optionValues.count else { return true }
        return table.optionValues[index]
    }

    private static let identityInsertEngines: Set<String> = ["SQL Server", "Dameng"]

    private func writeTableData(
        table: PluginExportTable,
        columnInfo: [PluginColumnInfo],
        dataSource: any PluginExportDataSource,
        to writer: SQLExportFileWriter,
        progress: PluginExportProgress,
        run: ExportRun
    ) async throws -> SQLExportStatementTally {
        var wroteAnyRows = false
        var tally = SQLExportStatementTally()

        let generatedColumns = columnInfo.filter(\.isGenerated).map(\.name)
        let generatedColumnNames = Set(generatedColumns.map(PluginExportSpelling.key))
        let primaryKeyColumns = columnInfo.filter(\.isPrimaryKey).map(\.name)
        let usesOverridingSystemValue = SqlDialect.from(databaseTypeId: dataSource.databaseTypeId) == .postgres
            && columnInfo.contains { $0.identityKind == .always }
        let tableRef = qualifiedRef(
            schema: table.databaseName, table: table.name, dataSource: dataSource, run: run)
        // SQL Server and DM8 reject an explicit IDENTITY value unless the table is opened for it. A writer scope, so a
        // part rotation inside the rows carries it into the next part (#2533).
        let needsIdentityInsert = Self.identityInsertEngines.contains(dataSource.databaseTypeId)
            && columnInfo.contains(where: \.isIdentity)
        let identityInsert = needsIdentityInsert
            ? SQLExportSessionScope.identityInsert(tableRef: tableRef, statementEnd: dataSource.dumpStatementEnd)
            : nil

        if !table.rowScope.isUnrestricted {
            let scopeNote = PluginExportUtilities.sanitizeForSQLComment(table.rowScope.summary)
            try writer.write("-- Rows narrowed to: \(scopeNote)\n")
        }
        if table.rowScope.hasRejectedFilter {
            run.metadataWarnings.append(String(
                format: String(localized:
                    "The row filter on %@ was not a single expression, so every row was exported."),
                table.name))
        }
        var encoder: SQLExportRowValueEncoder?
        var accumulator: SQLExportStatementAccumulator?

        // Raised only once a row is written under it: a table whose scope selected nothing still sends a header, and
        // any warning retitles the summary alert as a failure.
        var pendingModeWarning: String?

        // The byte budget can hold rows past batchSize, so IDENTITY_INSERT opens on the first statement, not a row count.
        func emit(_ statement: String) throws {
            if let warning = pendingModeWarning {
                if !run.metadataWarnings.contains(warning) {
                    run.metadataWarnings.append(warning)
                }
                pendingModeWarning = nil
            }
            guard !wroteAnyRows else {
                try writer.write(statement)
                return
            }
            wroteAnyRows = true
            try writer.write(statement, opening: identityInsert)
        }

        // The source counts the values it hands over, so it is told which of them the INSERTs leave out.
        var streamed = table
        streamed.unwrittenColumns = generatedColumns
        let chosen = Set(table.rowScope.columns.map(PluginExportSpelling.key))
        let variantTypes = SQLExportVariantTypes(
            columns: columnInfo.filter { !$0.isGenerated && (chosen.isEmpty || chosen.contains(PluginExportSpelling.key($0.name))) },
            databaseTypeId: dataSource.databaseTypeId,
            quoteIdentifier: dataSource.quoteIdentifier
        )
        streamed.addedSelectItems = variantTypes.selectItems
        streamed.readsValueTypes = true
        let stream: AsyncThrowingStream<PluginStreamElement, Error>
        switch run.excludedDescendants[run.node(for: table).identifier] {
        case .none: stream = dataSource.streamRows(for: streamed)
        case .all: stream = dataSource.streamRows(for: streamed, excludingDescendants: nil)
        case .these(let descendants): stream = dataSource.streamRows(for: streamed, excludingDescendants: descendants)
        }
        for try await element in stream {
            try progress.checkCancellation()

            switch element {
            case .header(let header):
                // A second header describes different columns: close the statement built under the first.
                if let statement = accumulator?.finish() {
                    try emit(statement)
                }
                if let accumulator { tally.merge(accumulator.tally) }
                // The outgoing encoder's count too, or values a first segment could not represent go unreported.
                if let encoder { tally.unrepresentableValues += encoder.unrepresentableValues.total }
                // Reached only when the column read before the definitions failed.
                if Self.isOracle(dataSource), header.columns.contains(where: Self.breaksLine) {
                    throw PluginObjectSourceError.notForScript(table.name)
                }
                let built = SQLExportRowValueEncoder(
                    columns: header.columns,
                    columnTypeNames: header.columnTypeNames ?? [],
                    excludedColumnNames: generatedColumnNames,
                    databaseTypeId: dataSource.databaseTypeId,
                    serverVersion: run.serverVersion,
                    variantTypes: variantTypes,
                    valueTypeColumns: header.valueTypeColumns,
                    escapeStringLiteral: dataSource.escapeStringLiteral
                )
                guard !built.writesNothing else {
                    encoder = nil
                    accumulator = nil
                    continue
                }
                encoder = built
                let statementWriter = makeStatementAccumulator(
                    tableRef: tableRef,
                    columns: header.columns,
                    encoder: built,
                    primaryKeyColumns: primaryKeyColumns,
                    usesOverridingSystemValue: usesOverridingSystemValue,
                    options: run.options,
                    dataSource: dataSource)
                accumulator = statementWriter.accumulator
                pendingModeWarning = statementWriter.modeWarning
            case .rows(let rows):
                guard let encoder, let accumulator else { continue }
                for row in rows {
                    try progress.checkCancellation()
                    if let statement = accumulator.append(encoder.render(row)) {
                        try emit(statement)
                    }
                    progress.incrementRow()
                }
            }
        }

        // A Stop between the last row and the end of the stream would otherwise commit the dump and report success.
        try progress.checkCancellation()

        if let statement = accumulator?.finish() {
            try emit(statement)
        }
        if let accumulator { tally.merge(accumulator.tally) }
        if let encoder { tally.unrepresentableValues += encoder.unrepresentableValues.total }

        if wroteAnyRows, needsIdentityInsert {
            try writer.closeScope()
        }

        if wroteAnyRows {
            try writer.write("\n")
        }
        return tally
    }

    // The accumulator for one table, with its prefix and suffix rendered once, and whatever the
    // insert mode could not spell on this engine. The caller holds that warning until a row is
    // written under it rather than raising it here.
    private func makeStatementAccumulator(
        tableRef: String,
        columns: [String],
        encoder: SQLExportRowValueEncoder,
        primaryKeyColumns: [String],
        usesOverridingSystemValue: Bool,
        options: SQLExportOptions,
        dataSource: any PluginExportDataSource
    ) -> (accumulator: SQLExportStatementAccumulator, modeWarning: String?) {
        let quotedColumns = encoder.includedColumnIndices
            .map { dataSource.quoteIdentifier(columns[$0]) }
            .joined(separator: ", ")
        let rendered = SQLExportInsertRenderer(
            dialect: SqlDialect.from(databaseTypeId: dataSource.databaseTypeId),
            quoteIdentifier: dataSource.quoteIdentifier
        ).render(
            mode: options.insertMode,
            tableRef: tableRef,
            quotedColumns: quotedColumns,
            overriding: usesOverridingSystemValue ? " OVERRIDING SYSTEM VALUE" : "",
            columnNames: encoder.columnNames(from: columns),
            primaryKeyColumns: primaryKeyColumns
        )
        let accumulator = SQLExportStatementAccumulator(
            prefix: rendered.prefix,
            suffix: rendered.suffix,
            budget: statementBudget(for: dataSource.databaseTypeId, options: options),
            terminator: ";\(dataSource.dumpStatementEnd)\n")
        return (accumulator, rendered.warning)
    }

    // The row ceiling is the user's choice clamped by what the engine can parse, so a dialect that
    // rejects a multi-row `VALUES` gets one row per statement rather than a dump it cannot read.
    private func statementBudget(
        for databaseTypeId: String,
        options: SQLExportOptions
    ) -> SQLExportStatementBudget {
        SQLExportStatementBudget(
            maxRows: min(
                options.batchSize,
                SQLMultiRowInsert.maximumRowsPerStatement(forDatabaseTypeId: databaseTypeId)),
            maxBytes: options.maxStatementBytes)
    }
}
