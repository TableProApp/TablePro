//
//  PostgreSQLCatalogExport.swift
//  PostgreSQLDriverPlugin
//

import Foundation
import os
import TableProLogRedaction
import TableProPluginKit
import TableProPostgreSQLCore

nonisolated struct PostgreSQLCatalogRead: Equatable, Sendable {
    let statement: String
    var namesRelativeTo: String?
}

// The catalog reads and statements an export needs, over whichever connection runs them. The plugin driver and the
// iOS driver each build one with their own read.
nonisolated struct PostgreSQLCatalogExport: Sendable {
    // `namesRelativeTo` nil runs the read with only pg_catalog on the path; a schema puts that schema first.
    typealias Read = @Sendable (_ statement: String, _ namesRelativeTo: String?) async throws -> [[PluginCellValue]]
    // Answers in the order asked, and throws what the first read that failed threw.
    typealias ReadAll = @Sendable (_ reads: [PostgreSQLCatalogRead]) async throws -> [[[PluginCellValue]]]

    static let tableDDLIncludesForeignKeys = false

    private static let logger = Logger(subsystem: "com.TablePro.PostgreSQLDriver", category: "PostgreSQLPluginDriver")
    private static let sequenceLogger = Logger(subsystem: "com.TablePro.PostgreSQLDriver", category: "Sequences")

    let read: Read
    let readAll: ReadAll?
    let currentSchema: String
    // The server version the session resolved: what the reads' column choices follow.
    let capabilities: PostgreSQLCapabilities
    // The reported version, read as modern when unknown: what the listing reads follow.
    let catalogCapabilities: PostgreSQLCapabilities
    let catalogPresence: PostgreSQLCatalogPresence?

    init(
        read: @escaping Read,
        readAll: ReadAll? = nil,
        currentSchema: String,
        capabilities: PostgreSQLCapabilities,
        catalogCapabilities: PostgreSQLCapabilities,
        catalogPresence: PostgreSQLCatalogPresence?
    ) {
        self.read = read
        self.readAll = readAll
        self.currentSchema = currentSchema
        self.capabilities = capabilities
        self.catalogCapabilities = catalogCapabilities
        self.catalogPresence = catalogPresence
    }

    var includesMaterializedViews: Bool {
        catalogPresence?.hasMaterializedViews ?? capabilities.hasMaterializedViewsCatalog
    }

    var includesSequencesCatalog: Bool {
        catalogPresence?.hasSequences ?? capabilities.hasSequencesCatalog
    }

    private func rows(_ statement: String, namesRelativeTo schema: String? = nil) async throws -> [[PluginCellValue]] {
        try await read(statement, schema)
    }

    // MARK: - Routines and triggers

    func fetchRoutines(schema: String?) async throws -> [PluginRoutineInfo] {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLObjectQueries.routineList(schema: resolvedSchema, capabilities: catalogCapabilities)
        return try await rows(query).compactMap { Self.routine(from: $0, fallbackSchema: resolvedSchema) }
    }

    static func routine(from row: [PluginCellValue], fallbackSchema: String) -> PluginRoutineInfo? {
        guard let name = row[safe: 1]?.asText else { return nil }
        let kind: PluginRoutineKind = row[safe: 6]?.asText == "p" ? .procedure : .function
        return PluginRoutineInfo(
            name: name,
            kind: kind,
            schema: row[safe: 2]?.asText ?? fallbackSchema,
            returnType: row[safe: 4]?.asText,
            language: row[safe: 5]?.asText,
            argumentSignature: row[safe: 3]?.asText,
            identity: row[safe: 0]?.asText,
            attributes: routineAttributes(row)
        )
    }

    func fetchRoutineDDL(_ routine: PluginRoutineInfo) async throws -> String {
        let resolvedSchema = routine.schema ?? currentSchema
        let query: String
        if let identity = routine.identity, !identity.isEmpty, Int(identity) != nil {
            query = PostgreSQLObjectQueries.routineDefinition(identity: identity)
        } else {
            query = PostgreSQLObjectQueries.routineDefinitionByName(
                name: routine.name,
                schema: resolvedSchema,
                arguments: routine.argumentSignature
            )
        }
        guard let ddl = try await rows(query).first?[safe: 0]?.asText, !ddl.isEmpty else {
            throw PluginObjectSourceError.notFound(routine.name)
        }
        return ddl
    }

    func fetchAllTriggers(schema: String?) async throws -> [PluginTriggerInfo] {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLObjectQueries.triggerList(schema: resolvedSchema, table: nil)
        return try await rows(query).compactMap { Self.trigger(from: $0, fallbackSchema: resolvedSchema) }
    }

    // The schema-wide builder with one more predicate, so one table's triggers never disagree with the list.
    func fetchTriggers(table: String, schema: String?) async throws -> [PluginTriggerInfo] {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLObjectQueries.triggerList(schema: resolvedSchema, table: table)
        let result = try await rows(query)
        let triggers = result.compactMap { Self.trigger(from: $0, fallbackSchema: resolvedSchema) }
        Self.logger.info("[trigger] postgres fetchTriggers schema=\(resolvedSchema, privacy: .private(mask: .hash)) table=\(table, privacy: .private(mask: .hash)) rows=\(result.count) parsed=\(triggers.count)")
        return triggers
    }

    func fetchTriggerDDL(_ trigger: PluginTriggerInfo) async throws -> String {
        if let definition = trigger.definition, !definition.isEmpty { return definition }
        let resolvedSchema = trigger.schema ?? currentSchema
        let query = PostgreSQLObjectQueries.triggerList(schema: resolvedSchema, table: trigger.table)
        let match = try await rows(query)
            .compactMap { Self.trigger(from: $0, fallbackSchema: resolvedSchema) }
            .first { $0.name.utf8.elementsEqual(trigger.name.utf8) }
        guard let definition = match?.definition, !definition.isEmpty else {
            throw PluginObjectSourceError.notFound(trigger.name)
        }
        return definition
    }

    static func trigger(from row: [PluginCellValue], fallbackSchema: String) -> PluginTriggerInfo? {
        guard let name = row[safe: 0]?.asText,
              let definition = row[safe: 7]?.asText
        else { return nil }
        var attributes: [PluginObjectAttribute] = []
        if let owner = row[safe: 8]?.asText, !owner.isEmpty {
            attributes.append(PluginObjectAttribute(label: "Owner", value: owner))
        }
        return PluginTriggerInfo(
            name: name,
            table: row[safe: 1]?.asText,
            schema: row[safe: 2]?.asText ?? fallbackSchema,
            timing: row[safe: 3]?.asText ?? "",
            event: row[safe: 4]?.asText ?? "",
            orientation: row[safe: 5]?.asText,
            statement: definition,
            definition: definition,
            enabled: PostgreSQLCatalogBoolean.isTrue(row[safe: 6]?.asText),
            attributes: attributes
        )
    }

    private static func routineAttributes(_ row: [PluginCellValue]) -> [PluginObjectAttribute] {
        var attributes: [PluginObjectAttribute] = []
        if let volatility = row[safe: 7]?.asText, !volatility.isEmpty {
            attributes.append(PluginObjectAttribute(label: "Volatility", value: volatility))
        }
        if let security = row[safe: 8]?.asText, !security.isEmpty {
            attributes.append(PluginObjectAttribute(label: "Security", value: security))
        }
        if let owner = row[safe: 9]?.asText, !owner.isEmpty {
            attributes.append(PluginObjectAttribute(label: "Owner", value: owner))
        }
        return attributes
    }

    // PostgreSQL allows `f(integer)` and `f(text)` in one schema, so a drop that names only `f` is ambiguous.
    func generateDropRoutineSQL(name: String, signature: String?, schema: String?, isFunction: Bool) -> String {
        let keyword = isFunction ? "FUNCTION" : "PROCEDURE"
        let arguments = (signature ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let qualified = PostgreSQLObjectQueries.qualifiedName(schema: schema ?? currentSchema, name: name)
        return "DROP \(keyword) IF EXISTS \(qualified)\(arguments)"
    }

    func generateDropTriggerSQL(name: String, table: String, schema: String?) -> String {
        let qualified = PostgreSQLObjectQueries.qualifiedName(schema: schema ?? currentSchema, name: table)
        return "DROP TRIGGER IF EXISTS \(PostgreSQLObjectQueries.quoteIdentifier(name)) ON \(qualified)"
    }

    // MARK: - Types

    func fetchUserDefinedTypes(schema: String?) async throws -> [PluginUserDefinedTypeInfo] {
        let query = PostgreSQLObjectQueries.userDefinedTypeList(
            schema: schema ?? currentSchema,
            identity: nil,
            capabilities: catalogCapabilities
        )
        return try await rows(query)
            .compactMap(PostgreSQLTypeDefinition.record(from:))
            .map(PostgreSQLTypeDefinition.info(from:))
    }

    // An identity is the oid this catalog handed out, looked up without a schema predicate because a moved type keeps
    // it; one that is not an oid is refused rather than widened into a listing.
    func fetchUserDefinedType(_ type: PluginUserDefinedTypeInfo) async throws -> PluginUserDefinedTypeInfo {
        if let identity = type.identity {
            guard let oid = UInt32(identity) else { throw PluginObjectSourceError.notFound(type.name) }
            let query = PostgreSQLObjectQueries.userDefinedTypeList(
                schema: nil,
                identity: String(oid),
                capabilities: catalogCapabilities
            )
            let match = try await rows(query)
                .compactMap(PostgreSQLTypeDefinition.record(from:))
                .first { $0.identity == String(oid) }
            guard let match else { throw PluginObjectSourceError.notFound(type.name) }
            return PostgreSQLTypeDefinition.info(from: match)
        }
        let query = PostgreSQLObjectQueries.userDefinedTypeList(
            schema: type.schema ?? currentSchema,
            identity: nil,
            capabilities: catalogCapabilities
        )
        let match = try await rows(query)
            .compactMap(PostgreSQLTypeDefinition.record(from:))
            .first { $0.name.utf8.elementsEqual(type.name.utf8) }
        guard let match else { throw PluginObjectSourceError.notFound(type.name) }
        return PostgreSQLTypeDefinition.info(from: match)
    }

    func fetchDependentTypes(table: String, schema: String?) async throws -> [(name: String, labels: [String])] {
        try await fetchDependentTypesForExport(table: table, schema: schema).map { (name: $0.name, labels: $0.labels) }
    }

    func fetchDependentTypesForExport(table: String, schema: String?) async throws -> [PluginEnumTypeInfo] {
        let query = PostgreSQLSchemaQueries.dependentEnumTypes(schema: schema ?? currentSchema, table: table)
        return try await rows(query).compactMap(Self.enumType)
    }

    func fetchAllDependentTypes(schema: String?) async throws -> [String: [PluginEnumTypeInfo]] {
        let query = PostgreSQLSchemaQueries.schemaDependentEnumTypes(schema: schema ?? currentSchema)
        return try await rowsByRelation(query).mapValues { $0.compactMap(Self.enumType) }
    }

    private static func enumType(_ row: [PluginCellValue]) -> PluginEnumTypeInfo? {
        guard let typeName = row[safe: 0]?.asText, let labels = row[safe: 1]?.asText else { return nil }
        return PluginEnumTypeInfo(
            name: typeName, labels: PostgreSQLTextArray.values(labels), schema: row[safe: 2]?.asText)
    }

    // MARK: - Schema-wide export reads

    // The sequence read only where pg_sequences lists each last value: before it, each is a read of its own.
    var schemaDDLReads: PluginExportBulkReads {
        let reads: PluginExportBulkReads = [.indexDDL, .commentDDL, .dependentTypes, .tableDDL]
        return includesSequencesCatalog ? reads.union(.dependentSequences) : reads
    }

    private func rowsByRelation(_ statement: String) async throws -> [String: [[PluginCellValue]]] {
        try Self.rowsByRelation(try await rows(statement))
    }

    // Keyed by the relation each row names last. A read at the row ceiling may have stopped inside a relation, and
    // Swift equates names the server keeps apart (NFC and NFD spellings), so either throws and each table reads alone.
    static func rowsByRelation(
        _ answer: [[PluginCellValue]],
        ceiling: Int = PluginRowLimits.emergencyMax
    ) throws -> [String: [[PluginCellValue]]] {
        guard answer.count < ceiling else {
            throw PostgreSQLCatalogReadError(message: "A schema-wide catalog read reached \(answer.count) rows")
        }
        try PluginNameSpellings.requireDistinctSpellings(answer.lazy.compactMap { $0.last?.asText })
        var grouped: [String: [[PluginCellValue]]] = [:]
        for row in answer {
            guard let relation = row.last?.asText else { continue }
            grouped[relation, default: []].append(row)
        }
        return grouped
    }

    // Three statements for the schema in place of four per table. Each table is rendered by the same `script` the
    // per-table read uses, from the same column, constraint and identity text, so the two give the same `CREATE TABLE`.
    func fetchAllTableDDL(schema: String?) async throws -> [String: String] {
        let resolvedSchema = schema ?? currentSchema
        async let columnRows = rowsByRelation(PostgreSQLSchemaQueries.allTablesDDLColumnsQuery(
            schema: resolvedSchema, capabilities: capabilities
        ))
        async let constraintRows = rowsByRelation(PostgreSQLSchemaQueries.allTablesDDLConstraintsQuery(
            schema: resolvedSchema, capabilities: capabilities
        ))
        async let identityRows = capabilities.hasIdentityColumns
            ? rowsByRelation(PostgreSQLTableDDL.identityQuery(schema: resolvedSchema, table: nil))
            : [:]
        let (columns, constraints, identityAnswer) = try await (columnRows, constraintRows, identityRows)
        let identity = await identitySequences(identityAnswer)
        var scripts: [String: String] = [:]
        for (table, rows) in columns {
            let definitions = rows.compactMap { $0.first?.asText }
            guard !definitions.isEmpty else { continue }
            let shape = PostgreSQLTableDDL.Shape(
                isUnlogged: rows.first?[safe: 1]?.asText == "u",
                storageParameters: rows.first?[safe: 2]?.asText?.nilIfEmpty
            )
            let name = PostgreSQLObjectQueries.qualifiedName(schema: resolvedSchema, name: table)
            let deferred = rows.compactMap { row in
                row.first?.asText.map {
                    PostgreSQLTableDDL.Column(definition: $0, name: row[safe: 3]?.asText, identityDefault: row[safe: 4]?.asText)
                }
            }
            scripts[table] = PostgreSQLTableDDL.script(
                name: name,
                definitions: definitions + (constraints[table] ?? []).compactMap { $0.first?.asText },
                shape: shape,
                partitions: [],
                afterCreate: PostgreSQLTableDDL.identityStatements(identity[table] ?? [], table: name)
                    + PostgreSQLTableDDL.identityDefaults(deferred, table: name)
            )
        }
        return scripts
    }

    // Each identity of each table, with the positions `pg_sequence_last_value` left NULL read in one statement.
    private func identitySequences(
        _ rows: [String: [[PluginCellValue]]]
    ) async -> [String: [PostgreSQLTableDDL.IdentitySequence]] {
        var sequences = rows.mapValues { tableRows in
            tableRows.compactMap { PostgreSQLTableDDL.IdentitySequence(row: $0.map(\.asText), capabilities: capabilities) }
        }
        let unread = sequences.values.joined().filter(\.needsPositionRead).compactMap { sequence in
            sequence.sequenceSchema.flatMap { schema in sequence.sequenceName.map { (schema: schema, name: $0) } }
        }
        guard !unread.isEmpty else { return sequences }
        let positions = await positions(of: unread)
        for (table, tableSequences) in sequences {
            sequences[table] = tableSequences.map { sequence in
                guard sequence.needsPositionRead, let name = sequence.sequenceName else { return sequence }
                var read = sequence
                read.position = positions[Array(name.utf8)]
                return read
            }
        }
        return sequences
    }

    // Each parent with its schema in INHERITS order, and every table below, keyed by the table's name.
    func fetchAllTableInheritance(schema: String?) async throws -> [String: PluginTableInheritance] {
        let resolvedSchema = schema ?? currentSchema
        async let parentRows = rowsByRelation(PostgreSQLTableDDL.parentsQuery(schema: resolvedSchema, capabilities: capabilities))
        async let descendantRows = rowsByRelation(
            PostgreSQLTableDDL.descendantsQuery(schema: resolvedSchema, capabilities: capabilities)
        )
        let (parents, descendants) = try await (parentRows, descendantRows)
        // Each read checks its own names; a child in one spelling and a parent in another meet only here.
        try PluginNameSpellings.requireDistinctSpellings(Array(parents.keys) + Array(descendants.keys))
        func tables(_ rows: [[PluginCellValue]]) -> [ForeignKeyTopologicalSort.Table] {
            rows.compactMap { row in
                guard let tableSchema = row[safe: 0]?.asText, let name = row[safe: 1]?.asText else { return nil }
                return ForeignKeyTopologicalSort.Table(name: name, schema: tableSchema)
            }
        }
        var answer: [String: PluginTableInheritance] = [:]
        for table in Set(parents.keys).union(descendants.keys) {
            answer[table] = PluginTableInheritance(
                parents: tables(parents[table] ?? []),
                descendants: tables(descendants[table] ?? [])
            )
        }
        return answer
    }

    // `ONLY` leaves out every descendant's rows, as pg_dump's COPY ONLY does; a descendant the dump does not write keeps
    // its rows in the parent's, read by `tableoid`.
    static func rowSource(of qualifiedName: String, excludingDescendants descendants: [String]?) -> PluginRowSource? {
        guard let descendants else { return PluginRowSource(from: "ONLY \(qualifiedName)") }
        guard !descendants.isEmpty else { return nil }
        let oids = descendants.map { "\(PostgreSQLObjectQueries.quoteLiteral($0))::pg_catalog.regclass" }
        return PluginRowSource(
            from: qualifiedName,
            condition: "tableoid OPERATOR(pg_catalog.<>) ALL (ARRAY[\(oids.joined(separator: ", "))]::pg_catalog.oid[])"
        )
    }

    func fetchAllIndexDDL(schema: String?) async throws -> [String: [String]] {
        let resolvedSchema = schema ?? currentSchema
        async let checkRows = rowsByRelation(
            PostgreSQLSchemaQueries.notValidChecksQuery(schema: resolvedSchema, table: nil)
        )
        async let postDataRows = rowsByRelation(PostgreSQLTableDDL.postDataQuery(
            schema: resolvedSchema, table: nil, capabilities: capabilities
        ))
        let grouped = try await rowsByRelation(PostgreSQLIndexQueries.schemaStandaloneIndexQuery(schema: resolvedSchema))
        var invalid = 0
        var statements = grouped.mapValues { rows in
            let indexes = PostgreSQLIndexQueries.standaloneIndexes(rows: rows)
            invalid += indexes.invalidNames.count
            return indexes.definitions.map(PostgreSQLTableDDL.indexCoveringPartitions)
        }
        if invalid > 0 {
            Self.logger.info("Left out \(invalid) invalid index(es) across the schema")
        }
        let (checks, postData) = try await (checkRows, postDataRows)
        for grouped in [checks, postData] {
            for (relation, rows) in grouped {
                statements[relation, default: []] += rows.compactMap { $0.first?.asText }
            }
        }
        return statements
    }

    func fetchAllCommentDDL(schema: String?) async throws -> [String: [String]] {
        let resolvedSchema = schema ?? currentSchema
        let grouped = try await rowsByRelation(PostgreSQLCommentStatements.schemaCatalogQuery(schema: resolvedSchema))
        var statements: [String: [String]] = [:]
        for (relation, rows) in grouped {
            statements[relation] = PostgreSQLCommentStatements.statements(
                name: relation,
                schema: resolvedSchema,
                rows: rows.map { $0.map(\.asText) }
            )
        }
        return statements
    }

    func fetchAllDependentSequences(schema: String?) async throws -> [String: [PluginSequenceInfo]] {
        guard includesSequencesCatalog else {
            throw PostgreSQLCatalogReadError(message: "This server has no pg_sequences to read every table's sequences from")
        }
        return try await exportSequences(schema: schema ?? currentSchema, table: nil)
    }

    // A default may read a sequence of another schema, so each is read, keyed and qualified by its own schema.
    private func exportSequences(schema: String, table: String?) async throws -> [String: [PluginSequenceInfo]] {
        let readers = try await rowsByRelation(PostgreSQLSequenceQueries.exportReaders(schema: schema, table: table))
        var named: [[UInt8]: (schema: String, names: [String])] = [:]
        for row in readers.values.joined() {
            guard let sequenceSchema = row[safe: 0]?.asText, let name = row[safe: 1]?.asText else { continue }
            named[Array(sequenceSchema.utf8), default: (sequenceSchema, [])].names.append(name)
        }
        var definitions: [[UInt8]: [[UInt8]: PostgreSQLSequenceDefinition]] = [:]
        for (key, entry) in named {
            // Swift's String equates names the server keeps apart, so they are told apart by their bytes.
            let names = Dictionary(entry.names.map { (Array($0.utf8), $0) }, uniquingKeysWith: { first, _ in first })
                .sorted { $0.key.lexicographicallyPrecedes($1.key) }
                .map(\.value)
            let read = try await sequenceDefinitions(schema: entry.schema, dependentOnTable: nil, namedAnyOf: names)
            definitions[key] = Dictionary(read.map { (Array($0.name.utf8), $0) }, uniquingKeysWith: { first, _ in first })
        }
        var sequences: [String: [PluginSequenceInfo]] = [:]
        for (relation, rows) in readers {
            sequences[relation] = rows.compactMap { row in
                guard let sequenceSchema = row[safe: 0]?.asText, let name = row[safe: 1]?.asText,
                      let definition = definitions[Array(sequenceSchema.utf8)]?[Array(name.utf8)] else { return nil }
                return Self.exportedSequence(
                    definition,
                    schema: sequenceSchema,
                    readingColumns: PostgreSQLTextArray.values(row[safe: 2]?.asText)
                )
            }
        }
        return sequences
    }

    private static func exportedSequence(
        _ definition: PostgreSQLSequenceDefinition,
        schema: String,
        readingColumns: [String],
        ddl: String? = nil
    ) -> PluginSequenceInfo {
        PluginSequenceInfo(
            name: definition.name,
            ddl: ddl ?? definition.exportDDL(schema: schema),
            ownedByTable: definition.ownedByTable,
            ownedByColumn: definition.ownedByColumn,
            schema: schema,
            isIdentity: definition.isIdentitySequence,
            readingColumns: readingColumns,
            position: definition.position.map { PluginSequencePosition(lastValue: $0.lastValue, isCalled: $0.isCalled) }
        )
    }

    // MARK: - Sequences

    func fetchDependentSequences(table: String, schema: String?) async throws -> [(name: String, ddl: String)] {
        let definitions = try await sequenceDefinitions(schema: schema ?? currentSchema, dependentOnTable: table)
        return definitions.filter { !$0.isIdentitySequence(of: table) }.map { (name: $0.name, ddl: $0.ddl) }
    }

    func fetchDependentSequencesForExport(table: String, schema: String?) async throws -> [PluginSequenceInfo] {
        // The read names the table by its exact bytes, so every row it returns is that table's.
        try await exportSequences(schema: schema ?? currentSchema, table: table).values.flatMap { $0 }
    }

    // The sequences an export lists as objects of their own. An identity column's sequence is its table's, as pg_dump
    // treats it: the table's DDL creates it under its name, and a CREATE SEQUENCE ahead of that would take the name,
    // so its object says so instead.
    func fetchSequences(schema: String?) async throws -> [PluginSequenceInfo] {
        let schemaName = schema ?? currentSchema
        let definitions = try await sequenceDefinitions(schema: schemaName, dependentOnTable: nil)
        return definitions.map { definition in
            Self.exportedSequence(
                definition, schema: schemaName, readingColumns: [], ddl: definition.identityNote(schema: schemaName)
            )
        }
    }

    func fetchSequenceDetails(sequence: String, schema: String?) async throws -> PluginSequenceDetails? {
        let schemaName = schema ?? currentSchema
        let definitions = try await sequenceDefinitions(schema: schemaName, dependentOnTable: nil, named: sequence)
        guard let definition = definitions.first else { return nil }
        return definition.details(schema: schemaName, position: await position(schema: schemaName, sequence: sequence))
    }

    func sequenceDDL(sequence: String, schema: String) async throws -> String? {
        let definitions = try await sequenceDefinitions(schema: schema, dependentOnTable: nil, named: sequence)
        return definitions.first?.qualifiedDDL(schema: schema)
    }

    // Needs SELECT on the sequence; a role without it gets no position rather than a guess.
    private func position(schema: String, sequence: String) async -> PostgreSQLSequencePosition? {
        do {
            let query = PostgreSQLSequencePosition.query(schema: schema, sequence: sequence)
            return PostgreSQLSequencePosition(row: try await rows(query).first)
        } catch {
            Self.sequenceLogger.debug(
                "Sequence position unavailable for \(sequence, privacy: .private(mask: .hash)): \(error.localizedDescription)"
            )
            return nil
        }
    }

    private func sequenceDefinitions(
        schema: String,
        dependentOnTable table: String?,
        named sequence: String? = nil,
        namedAnyOf names: [String]? = nil
    ) async throws -> [PostgreSQLSequenceDefinition] {
        let source = PostgreSQLSequenceQueries.source(hasSequencesCatalog: includesSequencesCatalog)
        let listing = try await rows(PostgreSQLSequenceQueries.sequenceList(
            schema: schema, dependentOnTable: table, source: source, named: sequence, namedAnyOf: names
        ))
        let definitions = PostgreSQLSequenceQueries.definitions(from: listing)
        let unread = definitions.filter(\.needsLastValueRead).map { (schema: schema, name: $0.name) }
        let positions = await positions(of: unread)
        return definitions.map { definition in
            guard definition.needsLastValueRead else { return definition }
            return definition.withPosition(positions[Array(definition.name.utf8)])
        }
    }

    // One read for them all; a sequence dropped or revoked since the listing then costs only its own position.
    private func positions(of sequences: [(schema: String, name: String)]) async -> [[UInt8]: PostgreSQLSequencePosition] {
        guard !sequences.isEmpty else { return [:] }
        var positions: [[UInt8]: PostgreSQLSequencePosition] = [:]
        if sequences.count > 1, let answer = try? await rows(PostgreSQLSequencePosition.query(sequences)) {
            for row in answer {
                guard let index = row[safe: 0]?.asText.flatMap({ Int($0) }), sequences.indices.contains(index),
                      let position = PostgreSQLSequencePosition(row: Array(row.dropFirst())) else { continue }
                positions[Array(sequences[index].name.utf8)] = position
            }
            return positions
        }
        for sequence in sequences {
            positions[Array(sequence.name.utf8)] = await position(schema: sequence.schema, sequence: sequence.name)
        }
        return positions
    }

    // MARK: - Columns

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let answers = try await columnCatalog(schema: schema ?? currentSchema, table: table)
        let spellings = answers.spellings[table] ?? [:]
        let columnDDL = answers.columnDDL[table] ?? [:]
        return answers.columns.compactMap { row in
            Self.column(row, tableNameOffset: 0, catalog: answers.types, spellings: spellings, columnDDL: columnDDL)
        }
    }

    // The spelling and DDL rows count too: a privilege can leave a relation out of the column read alone.
    func fetchAllColumns(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        let answers = try await columnCatalog(schema: schema ?? currentSchema, table: nil)
        try PluginNameSpellings.requireDistinctSpellings(
            answers.columns.compactMap { $0.first?.asText } + answers.spelledRelations
        )
        return Self.columnsByTable(answers)
    }

    func fetchAllColumnsForExport(schema: String?) async throws -> [String: [PluginColumnInfo]] {
        try await fetchAllColumns(schema: schema)
    }

    private static func columnsByTable(_ answers: ColumnCatalog) -> [String: [PluginColumnInfo]] {
        var allColumns: [String: [PluginColumnInfo]] = [:]
        for row in answers.columns {
            guard row.count >= 5, let tableName = row[0].asText else { continue }
            let tableDDL = answers.columnDDL[tableName] ?? [:]
            let tableSpellings = answers.spellings[tableName] ?? [:]
            if let column = Self.column(
                row, tableNameOffset: 1, catalog: answers.types, spellings: tableSpellings, columnDDL: tableDDL
            ) {
                allColumns[tableName, default: []].append(column)
            }
        }
        return allColumns
    }

    private struct ColumnCatalog {
        let types: PostgresTypeCatalog
        let columns: [[PluginCellValue]]
        let spellings: [String: [String: PostgreSQLColumnSpelling]]
        let columnDDL: [String: [String: PostgreSQLCatalogColumnDDL]]
        // The relations the spelling and DDL reads name, which a privilege can leave out of the column read.
        let spelledRelations: [String]
    }

    private func columnCatalog(schema: String, table: String?) async throws -> ColumnCatalog {
        let answers = try await allRows([
            PostgreSQLCatalogRead(statement: PostgreSQLSchemaQueries.enumLabelQuery(schema: schema, table: table)),
            PostgreSQLCatalogRead(statement: PostgreSQLSchemaQueries.arrayTypeQuery(schema: schema, table: table)),
            PostgreSQLCatalogRead(statement: PostgreSQLSchemaQueries.columnsQuery(
                schema: schema,
                table: table,
                capabilities: capabilities,
                includeMaterializedViews: includesMaterializedViews
            )),
            PostgreSQLCatalogRead(
                statement: PostgreSQLSchemaQueries.columnSpellingQuery(schema: schema, table: table, capabilities: capabilities),
                namesRelativeTo: schema
            ),
            PostgreSQLCatalogRead(
                statement: PostgreSQLSchemaQueries.columnDDLQuery(schema: schema, table: table, capabilities: capabilities)
            )
        ])
        return ColumnCatalog(
            types: PostgresTypeCatalog(
                enumLabels: Self.enumLabelMap(rows: answers[0]),
                arrayTypes: Self.arrayTypeMap(rows: answers[1])
            ),
            columns: answers[2],
            spellings: PostgreSQLSchemaQueries.columnSpellings(rows: answers[3]),
            columnDDL: PostgreSQLSchemaQueries.columnDDL(rows: answers[4]),
            spelledRelations: (answers[3] + answers[4]).compactMap { $0.first?.asText }
        )
    }

    private func allRows(_ reads: [PostgreSQLCatalogRead]) async throws -> [[[PluginCellValue]]] {
        if let readAll { return try await readAll(reads) }
        var answers: [[[PluginCellValue]]] = []
        for read in reads {
            answers.append(try await rows(read.statement, namesRelativeTo: read.namesRelativeTo))
        }
        return answers
    }

    private static func enumLabelMap(rows: [[PluginCellValue]]) -> [String: [String]] {
        var map: [String: [String]] = [:]
        for row in rows {
            guard let schemaName = row[safe: 0]?.asText,
                  let typeName = row[safe: 1]?.asText else { continue }
            let key = PostgresColumnTypeResolver.qualifiedName(schema: schemaName, name: typeName)
            var labels = map[key] ?? []
            if let label = row[safe: 2]?.asText {
                labels.append(label)
            }
            map[key] = labels
        }
        return map
    }

    private static func arrayTypeMap(rows: [[PluginCellValue]]) -> [String: PostgresArrayTypeInfo] {
        var map: [String: PostgresArrayTypeInfo] = [:]
        for row in rows {
            guard let schemaName = row[safe: 0]?.asText,
                  let arrayTypeName = row[safe: 1]?.asText,
                  let elementTypeName = row[safe: 2]?.asText,
                  let elementKind = row[safe: 3]?.asText?.first else { continue }
            let key = PostgresColumnTypeResolver.qualifiedName(schema: schemaName, name: arrayTypeName)
            map[key] = PostgresArrayTypeInfo(elementTypeName: elementTypeName, elementTypeKind: elementKind)
        }
        return map
    }

    // Scoped to the types the read's own columns use and read fresh: a cache goes stale on the next `CREATE TYPE`.
    private func fetchTypeCatalog(schema: String, table: String?) async throws -> PostgresTypeCatalog {
        let enumLabels = Self.enumLabelMap(rows: try await rows(PostgreSQLSchemaQueries.enumLabelQuery(schema: schema, table: table)))
        let arrayTypes = Self.arrayTypeMap(rows: try await rows(PostgreSQLSchemaQueries.arrayTypeQuery(schema: schema, table: table)))
        return PostgresTypeCatalog(enumLabels: enumLabels, arrayTypes: arrayTypes)
    }

    private static func column(
        _ row: [PluginCellValue],
        tableNameOffset: Int,
        catalog: PostgresTypeCatalog,
        spellings: [String: PostgreSQLColumnSpelling],
        columnDDL: [String: PostgreSQLCatalogColumnDDL]
    ) -> PluginColumnInfo? {
        let nameIdx = tableNameOffset
        let typeIdx = tableNameOffset + 1
        let nullableIdx = tableNameOffset + 2
        let collationIdx = tableNameOffset + 4
        let commentIdx = tableNameOffset + 5
        let udtIdx = tableNameOffset + 6
        let pkIdx = tableNameOffset + 7
        let identityIdx = tableNameOffset + 8
        let generatedIdx = tableNameOffset + 9
        let udtSchemaIdx = tableNameOffset + 10
        let domainNameIdx = tableNameOffset + 13
        let identityStartIdx = tableNameOffset + 14
        let identityIncrementIdx = tableNameOffset + 15

        guard row.count > typeIdx,
              let name = row[nameIdx].asText,
              let rawDataType = row[typeIdx].asText
        else { return nil }
        let spelling = spellings[name]

        let udtName = row.count > udtIdx ? row[udtIdx].asText : nil
        let udtSchema = row.count > udtSchemaIdx ? row[udtSchemaIdx].asText : nil
        let resolution = PostgresColumnTypeResolver.resolve(
            rawDataType: rawDataType,
            udtSchema: udtSchema,
            udtName: udtName,
            enumLabelsByQualifiedName: catalog.enumLabels,
            arrayTypesByQualifiedName: catalog.arrayTypes
        )
        let typeSpelling = PostgreSQLColumnTypeSpelling.resolve(
            declaredType: spelling?.declaredType,
            informationSchemaType: rawDataType,
            domainName: row.count > domainNameIdx ? row[domainNameIdx].asText : nil,
            udtSchema: udtSchema,
            resolved: resolution
        )

        let isNullable = row.count > nullableIdx && row[nullableIdx].asText == "YES"
        let collation = row.count > collationIdx ? row[collationIdx].asText : nil
        let comment = row.count > commentIdx ? row[commentIdx].asText : nil
        let isPk = row.count > pkIdx && row[pkIdx].asText == "YES"
        let attidentity = row.count > identityIdx ? row[identityIdx].asText : nil
        let attgenerated = row.count > generatedIdx ? row[generatedIdx].asText : nil

        let charset: String? = {
            guard let coll = collation, coll.contains(".") else { return nil }
            return coll.components(separatedBy: ".").last
        }()

        return PluginColumnInfo(
            name: name,
            dataType: typeSpelling.dataType,
            isNullable: isNullable,
            isPrimaryKey: isPk,
            defaultValue: spelling?.defaultValue,
            charset: charset,
            collation: collation,
            comment: comment?.isEmpty == false ? comment : nil,
            identityKind: identityKind(attidentity),
            isGenerated: attgenerated == "s" || attgenerated == "v",
            allowedValues: resolution.allowedValues,
            generationExpression: spelling?.generationExpression,
            generationKind: generationKind(attgenerated),
            ddlSpelling: columnDDL[name]?.typeSpelling,
            ddlDefault: columnDDL[name]?.defaultExpression,
            ddlGenerationExpression: columnDDL[name]?.generationExpression,
            ddlCollation: columnDDL[name]?.collation,
            classificationTypeName: typeSpelling.classificationTypeName,
            columnCheck: nil,
            identity: identityKind(attidentity).map { kind in
                PluginIdentityOptions(
                    seed: row.count > identityStartIdx ? row[identityStartIdx].asText ?? "" : "",
                    increment: row.count > identityIncrementIdx ? row[identityIncrementIdx].asText ?? "" : "",
                    kind: kind
                )
            }
        )
    }

    // PostgreSQL 18 added virtual generated columns ('v'); reading only 's' left them writable.
    private static func generationKind(_ attgenerated: String?) -> GenerationKind? {
        switch attgenerated {
        case "s": return .stored
        case "v": return .virtual
        default: return nil
        }
    }

    private static func identityKind(_ attidentity: String?) -> IdentityKind? {
        switch attidentity {
        case "a": return .always
        case "d": return .byDefault
        default: return nil
        }
    }

    // MARK: - Foreign keys

    func fetchForeignKeys(table: String, schema: String?) async throws -> [PluginForeignKeyInfo] {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLForeignKeyQueries.foreignKeyList(
            schema: resolvedSchema, table: table, capabilities: catalogCapabilities
        )
        let result = try await rows(query)
        let foreignKeys = result.compactMap { PostgreSQLForeignKeyRow($0)?.foreignKey }
        Self.logger.info("[fk] postgres fetchForeignKeys schema=\(resolvedSchema, privacy: .private(mask: .hash)) table=\(table, privacy: .private(mask: .hash)) rows=\(result.count) parsed=\(foreignKeys.count)")
        return foreignKeys
    }

    func fetchAllForeignKeys(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        let decoded = try await schemaForeignKeys(schema: schema)
        try PluginNameSpellings.requireDistinctSpellings(decoded.map(\.table))
        return Self.foreignKeysByTable(decoded)
    }

    func fetchAllForeignKeysForExport(schema: String?) async throws -> [String: [PluginForeignKeyInfo]] {
        try await fetchAllForeignKeys(schema: schema)
    }

    private func schemaForeignKeys(schema: String?) async throws -> [PostgreSQLForeignKeyRow] {
        let query = PostgreSQLForeignKeyQueries.foreignKeyList(
            schema: schema ?? currentSchema, table: nil, capabilities: catalogCapabilities
        )
        return try await rows(query).compactMap(PostgreSQLForeignKeyRow.init)
    }

    private static func foreignKeysByTable(_ decoded: [PostgreSQLForeignKeyRow]) -> [String: [PluginForeignKeyInfo]] {
        var grouped: [String: [PluginForeignKeyInfo]] = [:]
        for row in decoded {
            grouped[row.table, default: []].append(row.foreignKey)
        }
        return grouped
    }

    // MARK: - Definitions

    func fetchApproximateRowCount(table: String, schema: String?) async throws -> Int? {
        let query = PostgreSQLSchemaQueries.approximateRowCount(schema: schema ?? currentSchema, table: table)
        return PostgreSQLSchemaQueries.rowEstimate(reltuples: try await rows(query).first?[safe: 0]?.asText).map { Int($0) }
    }

    func fetchTableDDL(table: String, schema: String?) async throws -> String {
        let resolvedSchema = schema ?? currentSchema
        let columnsQuery = PostgreSQLSchemaQueries.tableDDLColumnsQuery(
            schema: resolvedSchema, table: table, capabilities: capabilities
        )
        let constraintsQuery = PostgreSQLSchemaQueries.tableDDLConstraintsQuery(schema: resolvedSchema, table: table)
        let shapeQuery = PostgreSQLTableDDL.shapeQuery(schema: resolvedSchema, table: table, capabilities: capabilities)

        async let columnsResult = rows(columnsQuery)
        async let constraintsResult = rows(constraintsQuery)
        async let shapeResult = try? rows(shapeQuery)
        async let identityResult = capabilities.hasIdentityColumns
            ? rows(PostgreSQLTableDDL.identityQuery(schema: resolvedSchema, table: table))
            : []

        let (cols, cons, identityAnswer) = try await (columnsResult, constraintsResult, identityResult)
        let identity = await identitySequences([table: identityAnswer])[table] ?? []
        let shapeRows = await shapeResult

        // pg_attribute covers views too, which would otherwise come back as a `CREATE TABLE` of their columns.
        if let relkind = cols.first?[safe: 1]?.asText,
           PostgreSQLViewDefinition.kind(forRelkind: relkind) != nil {
            return try await fetchViewDefinition(view: table, schema: resolvedSchema)
        }
        // A sequence's attributes are its state columns, not a table to recreate.
        if cols.first?[safe: 1]?.asText == "S",
           let ddl = try await sequenceDDL(sequence: table, schema: resolvedSchema) {
            return ddl
        }

        let columns = cols.compactMap { PostgreSQLTableDDL.Column(row: $0.map(\.asText)) }
        guard !columns.isEmpty else {
            throw PostgreSQLCatalogReadError(message: "Failed to fetch DDL for table '\(table)'")
        }

        var shape = PostgreSQLTableDDL.shape(fromRows: shapeRows?.map { $0.map(\.asText) })
        let name = PostgreSQLObjectQueries.qualifiedName(schema: resolvedSchema, name: table)
        let written = PostgreSQLTableDDL.columnDefinitions(columns, table: name, shape: shape, capabilities: capabilities)
        let parts = written.definitions + cons.compactMap { $0[0].asText }
        let afterCreate = written.afterCreate
            + PostgreSQLTableDDL.identityStatements(identity, table: name)
            + PostgreSQLTableDDL.identityDefaults(columns, table: name)
        var partitions: [PostgreSQLTableDDL.Partition] = []
        var partitionIndexes: [String] = []
        var partitionComments: [String] = []
        if shape.partitionKey != nil {
            let tree = try await rows(PostgreSQLTableDDL.partitionTreeQuery(schema: resolvedSchema, table: table))
            partitions = tree.compactMap { PostgreSQLTableDDL.partition(from: $0.map(\.asText)) }
            if !partitions.isEmpty {
                async let elementRows = rows(PostgreSQLTableDDL.partitionElementsQuery(
                    schema: resolvedSchema, table: table, scope: .below, capabilities: capabilities
                ))
                async let indexRows = rows(PostgreSQLTableDDL.partitionIndexesQuery(schema: resolvedSchema, table: table))
                async let commentRows = rows(PostgreSQLTableDDL.partitionCommentsQuery(schema: resolvedSchema, table: table))
                let elements = PostgreSQLTableDDL.elementsByPartition(try await elementRows.map { $0.map(\.asText) })
                partitions = partitions.map { partition in
                    var partition = partition
                    partition.elements = elements[partition.name] ?? []
                    return partition
                }
                partitionIndexes = try await indexRows.compactMap { $0.first?.asText }
                partitionComments = PostgreSQLTableDDL.partitionComments(try await commentRows.map { $0.map(\.asText) })
            }
        } else if shape.partitionOf != nil {
            let elementRows = try await rows(PostgreSQLTableDDL.partitionElementsQuery(
                schema: resolvedSchema, table: table, scope: .itself, capabilities: capabilities
            ))
            shape.partitionElements = PostgreSQLTableDDL.elementsByPartition(elementRows.map { $0.map(\.asText) })
                .values.first ?? []
        }

        return PostgreSQLTableDDL.script(
            name: name,
            definitions: parts,
            shape: shape,
            partitions: partitions,
            afterCreate: afterCreate,
            partitionIndexes: partitionIndexes,
            partitionComments: partitionComments
        )
    }


    // Rebuilt from the catalog with every name qualified: pg_views lost the options and the check option.
    func fetchViewDefinition(view: String, schema: String?) async throws -> String {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLViewDefinition.catalogQuery(name: view, schema: resolvedSchema)
        guard let row = try await rows(query).first,
              let catalogRow = PostgreSQLViewDefinition.parse(row: row.map(\.asText))
        else {
            throw PostgreSQLCatalogReadError(message: "Failed to fetch definition for view '\(view)'")
        }
        return PostgreSQLViewDefinition.statement(name: view, schema: resolvedSchema, row: catalogRow)
    }

    // `pg_get_indexdef` is what pg_dump emits, and it qualifies the table whatever the path holds. A NOT VALID check,
    // row-level security, rules and the rest of pg_dump's post-data follow: a dump runs these after the rows.
    func fetchIndexDDL(table: String, schema: String?) async throws -> [String] {
        let resolvedSchema = schema ?? currentSchema
        async let checks = rows(PostgreSQLSchemaQueries.notValidChecksQuery(schema: resolvedSchema, table: table))
        async let postData = rows(PostgreSQLTableDDL.postDataQuery(
            schema: resolvedSchema, table: table, capabilities: capabilities
        ))
        let indexes = try await fetchStandaloneIndexes(table: table, schema: resolvedSchema).definitions
            .map(PostgreSQLTableDDL.indexCoveringPartitions)
        return indexes + (try await checks + postData).compactMap { $0.first?.asText }
    }

    // One table's DDL shown on its own: the enum types and sequences it reads created first, each under its schema,
    // and after it its foreign keys and each serial's OWNED BY, which a dump writes after every table's rows.
    func fetchStandaloneTableDDL(table: String, schema: String?) async throws -> PluginStandaloneTableDDL {
        let resolvedSchema = schema ?? currentSchema
        async let enumRows = rows(PostgreSQLSchemaQueries.qualifiedDependentEnumTypes(schema: resolvedSchema, table: table))
        async let foreignKeyRows = rows(PostgreSQLTableDDL.foreignKeyStatementsQuery(schema: resolvedSchema, table: table))
        async let foreignKeyCommentRows = rows(PostgreSQLTableDDL.foreignKeyCommentsQuery(schema: resolvedSchema, table: table))
        let sequences = try await sequenceDefinitions(schema: resolvedSchema, dependentOnTable: table)
            .filter { !$0.isIdentitySequence(of: table) }
        let types = try await enumRows.compactMap { row -> String? in
            guard let name = row[safe: 0]?.asText, let labels = row[safe: 1]?.asText else { return nil }
            let quoted = PostgreSQLTextArray.values(labels).map(PostgreSQLObjectQueries.quoteLiteral)
            return "CREATE TYPE \(name) AS ENUM (\(quoted.joined(separator: ", ")));"
        }
        let foreignKeys = try await (foreignKeyRows + foreignKeyCommentRows).compactMap { $0.first?.asText }
        return PluginStandaloneTableDDL(
            before: types + sequences.map { $0.standaloneDDL(schema: resolvedSchema) },
            after: foreignKeys + sequences.compactMap { $0.ownedByStatement(schema: resolvedSchema) }
        )
    }

    func fetchStandaloneIndexes(table: String, schema: String) async throws -> PostgreSQLStandaloneIndexes {
        let query = PostgreSQLIndexQueries.standaloneIndexQuery(schema: schema, table: table)
        let indexes = PostgreSQLIndexQueries.standaloneIndexes(rows: try await rows(query))
        if !indexes.invalidNames.isEmpty {
            Self.logger.info(
                "Left out \(indexes.invalidNames.count) invalid index(es) on \(table, privacy: .private(mask: .hash))"
            )
        }
        return indexes
    }

    // A plain read: nothing here is deparsed by the server, so the session's path cannot change the answer.
    func fetchCommentDDL(table: String, schema: String?) async throws -> [String] {
        let resolvedSchema = schema ?? currentSchema
        let query = PostgreSQLCommentStatements.catalogQuery(name: table, schema: resolvedSchema)
        return PostgreSQLCommentStatements.statements(
            name: table,
            schema: resolvedSchema,
            rows: try await rows(query).map { $0.map(\.asText) }
        )
    }

    // MARK: - Principals

    func fetchPrincipals() async throws -> [PluginPrincipalInfo] {
        let memberships = try await fetchMemberships()
        let supportedAttributes = PostgreSQLVersionedStatements.roleAttributes(capabilities: capabilities)
        let query = PostgreSQLPrincipalQueries.principals(includeBypassRLS: capabilities.hasBypassRLS)
        return try await rows(query).compactMap { row -> PluginPrincipalInfo? in
            guard let name = row[safe: 0]?.asText else { return nil }
            let canLogin = PostgreSQLCatalogBoolean.isTrue(row[safe: 1]?.asText)
            let connectionLimit = row[safe: 8]?.asText.flatMap(Int.init)
            return PluginPrincipalInfo(
                ref: PluginPrincipalRef(name: name),
                isRole: !canLogin,
                canLogin: canLogin,
                attributes: Self.decodeAttributes(row: row, supported: supportedAttributes),
                memberOf: memberships[name] ?? [],
                connectionLimit: connectionLimit == -1 ? nil : connectionLimit,
                comment: row[safe: 9]?.asText
            )
        }
    }

    func fetchGrants(for principal: PluginPrincipalRef) async throws -> [PluginGrantInfo] {
        try await fetchGrantsAndRevokeBasis(for: principal).grants
    }

    // `basis`: what a REVOKE from this session would do to each grant read.
    func fetchGrantsAndRevokeBasis(
        for principal: PluginPrincipalRef
    ) async throws -> (grants: [PluginGrantInfo], basis: PostgreSQLRevokeBasis) {
        let role = principal.name
        let database = try await currentDatabaseName()
        let read = try await fetchDatabaseGrants(role: role)
            + fetchSchemaGrants(role: role, database: database)
            + fetchTableGrants(role: role, database: database)
            + fetchColumnGrants(role: role, database: database)
        return (
            read.map(\.grant),
            PostgreSQLRevokeBasis(
                taken: read.filter { $0.byRevoke == .taken }.map(\.held),
                kept: read.filter { $0.byRevoke == .kept }.map(\.held),
                undecided: read.filter { $0.byRevoke == .undecided }.map(\.held)
            )
        )
    }

    func currentDatabaseName() async throws -> String {
        try await rows(PostgreSQLPrincipalQueries.currentDatabase).first?[safe: 0]?.asText ?? ""
    }

    static func generateGrantSQL(changeSet: PluginPrincipalChangeSet) -> [String]? {
        grantBuilder(for: changeSet.principal).grantStatements(changeSet.grantsToAdd)
    }

    static func generateRevokeSQL(changeSet: PluginPrincipalChangeSet, held: PostgreSQLRevokeBasis?) -> [String]? {
        revokePlan(changeSet: changeSet, held: held).statements
    }

    // PostgreSQL revokes only the grants made by the role it runs the statement as, and says nothing about the rest, so
    // a revoke `held` reads as keeping its grant, or as one of several roles' to make, is refused. A table REVOKE also
    // takes that privilege off each of the grantee's columns, those its role made, so each one `held` reads as taken is
    // granted back, less those this change revokes; one it cannot name refuses the revoke. Each statement names one
    // privilege: PostgreSQL picks the role for every privilege a statement names together, and `held` was read for
    // one. Without `held` a table revoke is refused, since what it would take along is unknown.
    static func revokePlan(changeSet: PluginPrincipalChangeSet, held: PostgreSQLRevokeBasis?) -> PostgreSQLRevokePlan {
        let revoked = changeSet.grantsToRemove
        let tableRevokes = revoked.filter { $0.scope.tableName != nil && $0.scope.columnName == nil }
        if !tableRevokes.isEmpty {
            // An unqualified table is whichever the search path finds, so no held column grant can be matched to it.
            if tableRevokes.contains(where: { $0.scope.schemaName == nil }) {
                return .refused(String(
                    localized: "A table privilege can be revoked only on a table named with its schema."
                ))
            }
            guard held != nil else {
                return .refused(String(
                    localized: "Read this role's grants again before revoking a table privilege, so its column grants are kept."
                ))
            }
        }
        let basis = held ?? PostgreSQLRevokeBasis()
        // Looked up by key: a revoke across a few thousand tables compared every held grant with every removal, on the
        // main actor, each time the review was built.
        let revokedTargets = Set(revoked.compactMap { PrivilegeTarget($0) })
        let revokedTables = Set(tableRevokes.compactMap { PrivilegeTarget($0, wholeTable: true) })
        func revokes(_ held: PostgreSQLRevokeBasis.Held) -> Bool {
            PrivilegeTarget(held.grant).map(revokedTargets.contains) ?? false
        }
        func goesWithTableRevoke(_ held: PostgreSQLRevokeBasis.Held) -> Bool {
            held.grant.scope.columnName != nil
                && (PrivilegeTarget(held.grant, wholeTable: true).map(revokedTables.contains) ?? false)
                && !revokes(held)
        }
        // Who to connect as: the role that made the grant runs a revoke as itself, the owner never as another role.
        let undecided = basis.undecided.filter(revokes)
        if !undecided.isEmpty {
            return .refused(String(
                format: String(
                    localized: """
                        You belong to more than one role that can revoke this privilege, and PostgreSQL could run the \
                        revoke as one that did not grant it, which keeps it. Connect as %@, which granted it, then revoke it.
                        """
                ),
                grantorNames(undecided)
            ))
        }
        let kept = basis.kept.filter(revokes)
        let keptTargets = Set(kept.compactMap { PrivilegeTarget($0.grant) })
        let alsoTaken = basis.taken.filter { held in
            revokes(held) && (PrivilegeTarget(held.grant).map(keptTargets.contains) ?? false)
        }
        if !alsoTaken.isEmpty {
            // No one role's revoke takes them all, so naming one role would only send the person round to the next.
            return .refused(String(
                format: String(
                    localized: """
                        Several roles granted this privilege, %@, and a revoke removes only the grant of the role it runs \
                        as, so it cannot be revoked here. In a query tab, run the REVOKE as each of them.
                        """
                ),
                grantorNames(alsoTaken + kept)
            ))
        }
        if !kept.isEmpty {
            return .refused(String(
                format: String(
                    localized: """
                        PostgreSQL would keep this privilege: %@ granted it, and a revoke removes only the grants of the \
                        role it runs as. Connect as that role, then revoke it.
                        """
                ),
                grantorNames(kept)
            ))
        }
        let undecidedColumns = basis.undecided.filter(goesWithTableRevoke)
        if !undecidedColumns.isEmpty {
            return .refused(String(
                format: String(
                    localized: """
                        You belong to more than one role that can revoke this table privilege, and PostgreSQL could run \
                        the revoke as one that made a column grant of it. Connect as the table's owner, or as %@, which \
                        made the column grant, then revoke it.
                        """
                ),
                grantorNames(undecidedColumns)
            ))
        }
        let builder = grantBuilder(for: changeSet.principal)
        return .statements(
            onePrivilegeGroups(revoked, apartByOption: false).flatMap { builder.revokeStatements($0) }
                + onePrivilegeGroups(basis.taken.filter(goesWithTableRevoke).map(\.grant), apartByOption: true)
                    .flatMap { builder.grantStatements($0) }
        )
    }

    // Each name once, quoted as an identifier so a name with a comma reads as one.
    private static func grantorNames(_ held: [PostgreSQLRevokeBasis.Held]) -> String {
        var names: [String] = []
        for grantor in held.map(\.grantor) where !names.contains(where: { sameName($0, grantor) }) {
            names.append(grantor)
        }
        return names.map { PostgreSQLObjectQueries.quoteIdentifier($0) }.joined(separator: ", ")
    }

    // The grants one statement can name: one privilege on one object at one level, columns of one table together, and
    // for a GRANT one grant option. A grant named twice goes once. Groups keep the order their first grant came in.
    private static func onePrivilegeGroups(_ grants: [PluginGrantInfo], apartByOption: Bool) -> [[PluginGrantInfo]] {
        struct Key: Hashable {
            let isGrantable: Bool?
            let privilege: String?
            let level: Int
            // By bytes: PostgreSQL keeps NFC and NFD spellings apart.
            let object: [[UInt8]?]
        }
        var groups: [[PluginGrantInfo]] = []
        var groupsByKey: [Key: [Int]] = [:]
        for grant in grants {
            let scope = grant.scope
            let key = Key(
                isGrantable: apartByOption ? grant.isGrantable : nil,
                privilege: PluginPrivilegeName.sanitized(grant.privilege),
                level: level(of: scope),
                object: [scope.databaseName, scope.schemaName, scope.tableName].map { $0.map { Array($0.utf8) } }
            )
            // The builder merges columns `String` equates, so a column spelled the other way opens a group of its own.
            let open = groupsByKey[key, default: []].first { index in
                !groups[index].contains {
                    $0.scope.columnName == scope.columnName && !sameName($0.scope.columnName, scope.columnName)
                }
            }
            if let open {
                if !groups[open].contains(where: { sameName($0.scope.columnName, scope.columnName) }) {
                    groups[open].append(grant)
                }
            } else {
                groupsByKey[key, default: []].append(groups.count)
                groups.append([grant])
            }
        }
        return groups
    }

    private static func level(of scope: PluginPrivilegeScope) -> Int {
        switch scope {
        case .server: 0
        case .database: 1
        case .schema: 2
        case .table: 3
        case .column: 4
        @unknown default: -1
        }
    }

    // One privilege on one object, or with `wholeTable` on any level of one table. A privilege name that does not
    // sanitize has no key, so it matches nothing.
    private struct PrivilegeTarget: Hashable {
        let privilege: String
        let level: Int?
        // By bytes: PostgreSQL keeps NFC and NFD spellings apart.
        let names: [[UInt8]?]

        init?(_ grant: PluginGrantInfo, wholeTable: Bool = false) {
            guard let privilege = PluginPrivilegeName.sanitized(grant.privilege) else { return nil }
            let scope = grant.scope
            self.privilege = privilege
            level = wholeTable ? nil : PostgreSQLCatalogExport.level(of: scope)
            let table = [scope.databaseName, scope.schemaName, scope.tableName]
            names = (wholeTable ? table : table + [scope.columnName]).map { $0.map { Array($0.utf8) } }
        }
    }

    // Byte for byte: PostgreSQL keeps NFC and NFD spellings of a name apart, and Swift's == equates them.
    private static func sameName(_ lhs: String?, _ rhs: String?) -> Bool {
        switch (lhs, rhs) {
        case (nil, nil):
            true
        case let (lhs?, rhs?):
            lhs.utf8.elementsEqual(rhs.utf8)
        default:
            false
        }
    }

    private static func grantBuilder(for principal: PluginPrincipalRef) -> PluginGrantSQLBuilder {
        PluginGrantSQLBuilder(
            grantee: PostgreSQLObjectQueries.quoteIdentifier(principal.name),
            quoteIdentifier: { PostgreSQLObjectQueries.quoteIdentifier($0) },
            target: { grantTarget(for: $0) }
        )
    }

    private static func grantTarget(for scope: PluginPrivilegeScope) -> String? {
        let quote = PostgreSQLObjectQueries.quoteIdentifier
        switch scope {
        case .server:
            return nil
        case let .database(name):
            return "DATABASE \(quote(name))"
        case let .schema(_, schema):
            return "SCHEMA \(quote(schema))"
        case let .table(_, schema, table), let .column(_, schema, table, _):
            if let schema {
                return "TABLE \(quote(schema)).\(quote(table))"
            }
            return "TABLE \(quote(table))"
        @unknown default:
            return nil
        }
    }

    private func fetchMemberships() async throws -> [String: [String]] {
        var memberships: [String: [String]] = [:]
        for row in try await rows(PostgreSQLPrincipalQueries.memberships) {
            guard let member = row[safe: 0]?.asText,
                  let grantedRole = row[safe: 1]?.asText else { continue }
            memberships[member, default: []].append(grantedRole)
        }
        return memberships
    }

    private func fetchDatabaseGrants(role: String) async throws -> [ReadGrant] {
        try await rows(PostgreSQLPrincipalQueries.databaseGrants(role: role)).compactMap { row in
            guard let database = row[safe: 0]?.asText,
                  let privilege = row[safe: 1]?.asText else { return nil }
            let grant = PluginGrantInfo(
                privilege: privilege,
                scope: .database(database),
                isGrantable: PostgreSQLCatalogBoolean.isTrue(row[safe: 2]?.asText)
            )
            return ReadGrant(
                grant: grant, byRevoke: Self.revokeFate(row[safe: 3]), grantor: row[safe: 4]?.asText ?? ""
            )
        }
    }

    private func fetchSchemaGrants(
        role: String,
        database: String
    ) async throws -> [ReadGrant] {
        try await rows(PostgreSQLPrincipalQueries.schemaGrants(role: role)).compactMap { row in
            guard let schema = row[safe: 0]?.asText,
                  let privilege = row[safe: 1]?.asText else { return nil }
            let grant = PluginGrantInfo(
                privilege: privilege,
                scope: .schema(database: database, schema: schema),
                isGrantable: PostgreSQLCatalogBoolean.isTrue(row[safe: 2]?.asText)
            )
            return ReadGrant(
                grant: grant, byRevoke: Self.revokeFate(row[safe: 3]), grantor: row[safe: 4]?.asText ?? ""
            )
        }
    }

    private func fetchTableGrants(
        role: String,
        database: String
    ) async throws -> [ReadGrant] {
        try await rows(PostgreSQLPrincipalQueries.tableGrants(role: role)).compactMap { row in
            guard let schema = row[safe: 0]?.asText,
                  let table = row[safe: 1]?.asText,
                  let privilege = row[safe: 2]?.asText else { return nil }
            let grant = PluginGrantInfo(
                privilege: privilege,
                scope: .table(database: database, schema: schema, table: table),
                isGrantable: PostgreSQLCatalogBoolean.isTrue(row[safe: 3]?.asText)
            )
            return ReadGrant(
                grant: grant, byRevoke: Self.revokeFate(row[safe: 4]), grantor: row[safe: 5]?.asText ?? ""
            )
        }
    }

    struct ReadGrant {
        let grant: PluginGrantInfo
        let byRevoke: RevokeFate
        let grantor: String

        var held: PostgreSQLRevokeBasis.Held {
            PostgreSQLRevokeBasis.Held(grant: grant, grantor: grantor)
        }
    }

    // A verdict the read could not give counts as undecided, which refuses the revoke rather than guess.
    private static func revokeFate(_ cell: PluginCellValue?) -> RevokeFate {
        RevokeFate(rawValue: cell?.asText ?? "") ?? .undecided
    }

    // What a grant read says a one-privilege revoke from this session does to that grant.
    enum RevokeFate: String {
        case taken
        case kept
        case undecided
    }

    private func fetchColumnGrants(
        role: String,
        database: String
    ) async throws -> [ReadGrant] {
        try await rows(PostgreSQLPrincipalQueries.columnGrants(role: role)).compactMap { row in
            guard let schema = row[safe: 0]?.asText,
                  let table = row[safe: 1]?.asText,
                  let column = row[safe: 2]?.asText,
                  let privilege = row[safe: 3]?.asText else { return nil }
            let grant = PluginGrantInfo(
                privilege: privilege,
                scope: .column(database: database, schema: schema, table: table, column: column),
                isGrantable: PostgreSQLCatalogBoolean.isTrue(row[safe: 4]?.asText)
            )
            return ReadGrant(
                grant: grant, byRevoke: Self.revokeFate(row[safe: 5]), grantor: row[safe: 6]?.asText ?? ""
            )
        }
    }

    private static func decodeAttributes(
        row: [PluginCellValue],
        supported: Set<PostgreSQLRoleAttribute>
    ) -> [PluginPrincipalAttribute] {
        let columnOffsets: [(PostgreSQLRoleAttribute, Int)] = [
            (.superuser, 2),
            (.createdb, 3),
            (.createrole, 4),
            (.replication, 5),
            (.bypassrls, 6),
            (.inherit, 7)
        ]
        return columnOffsets.filter { supported.contains($0.0) }.map { attribute, offset in
            PluginPrincipalAttribute(
                key: attribute.rawValue,
                label: attribute.label,
                isEnabled: PostgreSQLCatalogBoolean.isTrue(row[safe: offset]?.asText)
            )
        }
    }
}

// The settings scope an export opens around its reads, on PostgreSQL's `pg_settings`, `set_config` and savepoints
// (measured on 17.11). CockroachDB and Redshift keep PluginKit's nil scopes.
nonisolated struct PostgreSQLSessionScope: Sendable {
    // Runs one setting statement on the session: inside a transaction under `PostgreSQLSessionScopeSQL`'s savepoint,
    // and throwing `PostgreSQLSessionScopeError.sessionNotIdle` when `requiresIdleSession` is set and it is not idle.
    typealias Setting = @Sendable (
        _ statement: PostgreSQLBoundStatement,
        _ requiresIdleSession: Bool
    ) async throws -> [[PluginCellValue]]

    private static let logger = Logger(subsystem: "com.TablePro.PostgreSQLDriver", category: "PostgreSQLSessionScope")

    let setting: Setting
    let transactionState: @Sendable () async -> PluginSessionTransactionState

    init(
        setting: @escaping Setting,
        transactionState: @escaping @Sendable () async -> PluginSessionTransactionState
    ) {
        self.setting = setting
        self.transactionState = transactionState
    }

    func open(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        switch purpose {
        case .preserve:
            guard let saved = await capture(PostgreSQLSessionScopeSQL.preservedNames),
                  !saved.isEmpty else { return nil }
            return PluginSessionScope(purpose: .preserve, saved: saved, applied: [])
        case .verbatimRead:
            return await openVerbatimRead()
        case .verbatimWrite:
            // What the read pins reads back the same under any settings; nil would make the host drop the read too.
            return PluginSessionScope(purpose: .verbatimWrite, saved: [], applied: [])
        case .relaxedForeignKeys:
            // `session_replication_role = replica` would also stop the target's user triggers, and needs a superuser.
            return nil
        @unknown default:
            return nil
        }
    }

    func close(_ scope: PluginSessionScope) async throws {
        guard !scope.saved.isEmpty else { return }
        try await restoreChanged(scope.saved)
    }

    private func openVerbatimRead() async -> PluginSessionScope? {
        guard PostgreSQLSessionScopeSQL.canOpenReadScope(in: await transactionState()) else {
            Self.logger.info("Read scope not opened: the session has a transaction open")
            return nil
        }
        let requested = PostgreSQLSessionScopeSQL.verbatimReadSettings
        let names = PostgreSQLSessionScopeSQL.verbatimReadNames
        guard let captured = await capture(names),
              let saved = PostgreSQLSessionScopeSQL.completeSettings(captured, names: names),
              let statement = PostgreSQLSessionScopeSQL.setStatement(requested)
        else {
            Self.logger.info("Read scope not opened: the server lacks one of its settings or the capture failed")
            return nil
        }
        do {
            let rows = try await setting(statement, true)
            let applied = PostgreSQLSessionScopeSQL.appliedSettings(
                requested,
                reportedRow: rows.first?.map(\.asText) ?? []
            )
            return PluginSessionScope(purpose: .verbatimRead, saved: saved, applied: applied)
        } catch PostgreSQLSessionScopeError.sessionNotIdle {
            Self.logger.info("Read scope not opened: a transaction opened before its settings were applied")
            return nil
        } catch {
            // One statement outside a transaction: a refusal rolls back all of it, so nothing needs putting back.
            Self.logger.error(
                "Read scope not opened, its settings were refused: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)"
            )
            return nil
        }
    }

    private func capture(_ names: [String]) async -> [PluginSessionSetting]? {
        guard PostgreSQLSessionScopeSQL.canRestore(in: await transactionState()) else {
            Self.logger.info("Session scope not opened: the session is in an aborted transaction")
            return nil
        }
        do {
            let rows = try await setting(PostgreSQLSessionScopeSQL.captureStatement(names: names), false)
            return PostgreSQLSessionScopeSQL.settings(fromRows: rows.map { $0.map(\.asText) }, names: names)
        } catch {
            Self.logger.error(
                "Session settings capture failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)"
            )
            return nil
        }
    }

    // Nothing is sent in an aborted transaction: the server would refuse it, and the rollback the session still needs
    // reverts only what the transaction itself set, so the caller is told rather than left to assume.
    private func restoreChanged(_ saved: [PluginSessionSetting]) async throws {
        guard PostgreSQLSessionScopeSQL.canRestore(in: await transactionState()) else {
            Self.logger.error("Session settings not restored: the session is in an aborted transaction")
            throw PostgreSQLSessionScopeError.abortedTransaction
        }
        let names = saved.map(\.name)
        let rows = try await setting(PostgreSQLSessionScopeSQL.captureStatement(names: names), false)
        let current = PostgreSQLSessionScopeSQL.settings(fromRows: rows.map { $0.map(\.asText) }, names: names)

        var refused: [String] = []
        for changed in PostgreSQLSessionScopeSQL.changedSettings(saved: saved, current: current) {
            guard let statement = PostgreSQLSessionScopeSQL.setStatement([changed]) else { continue }
            do {
                _ = try await setting(statement, false)
            } catch {
                refused.append(changed.name)
                Self.logger.error(
                    "Restoring \(changed.name, privacy: .public) failed: \(LogRedaction.publicDescription(of: error), privacy: .public) \(error.localizedDescription, privacy: .private)"
                )
            }
        }
        guard refused.isEmpty else { throw PostgreSQLSessionScopeError.restoreRefused(refused) }
    }
}

// Shown as the driver's own errors are, so a failed read reads the same on either app.
nonisolated struct PostgreSQLCatalogReadError: PluginDriverError {
    let message: String

    var pluginErrorMessage: String { message }
}
