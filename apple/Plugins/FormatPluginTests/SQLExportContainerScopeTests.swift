//
//  SQLExportContainerScopeTests.swift
//  FormatPluginTests
//

import Foundation
import TableProPluginKit
import Testing

private let composed = "caf\u{E9}"
private let decomposed = "cafe\u{301}"

// Answers as the engine does: a definition the server hands back bare stays bare whatever schema it lives in.
private final class ContainerCatalog: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId: String
    var namesSchemaInTables = true
    var sequences: [String: [PluginSequenceInfo]] = [:]
    var types: [String: [PluginEnumTypeInfo]] = [:]
    var indexDDL: [String: [String]] = [:]
    var driverDrops: [String: String] = [:]
    var storedDefinitions: [String: String] = [:]
    // By schema and name. A sequence the source lists comes back bare unless a definition is given here.
    var sequenceDefinitions: [String: String] = [:]
    // By schema and name, a chosen sequence as its listing reads it.
    var listedSequences: [String: PluginSequenceInfo] = [:]
    var supportsCascadeDrop = false
    var lexicalFeatures: SQLLexicalFeatures = []
    var doublesBackslashes = false
    var columns: [String: [PluginColumnInfo]] = [:]
    var foreignKeys: [String: [PluginForeignKeyInfo]] = [:]
    var unreadableDefinitions: Set<String> = []
    var unreadableSequences: Set<String> = []

    init(_ databaseTypeId: String) {
        self.databaseTypeId = databaseTypeId
    }

    func quoteIdentifier(_ identifier: String) -> String {
        switch databaseTypeId {
        case "MySQL", "StarRocks": return "`\(identifier)`"
        case "SQL Server": return "[\(identifier)]"
        default: return "\"\(identifier)\""
        }
    }

    func escapeStringLiteral(_ value: String) -> String {
        doublesBackslashes ? value.replacingOccurrences(of: "\\", with: "\\\\") : value
    }

    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id"], columnTypeNames: ["INTEGER"])))
            continuation.yield(.rows([[.text(table == "paths" ? "C:\\new" : "1")]]))
            continuation.finish()
        }
    }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        if unreadableDefinitions.contains(table) { throw CocoaError(.fileReadNoPermission) }
        if let stored = storedDefinitions[table] { return stored }
        let name = quoteIdentifier(table)
        let container = namesSchemaInTables && !databaseName.isEmpty ? quoteIdentifier(databaseName) + "." : ""
        return "CREATE TABLE \(container)\(name) (id INTEGER);"
    }

    func fetchObjectDDL(_ object: PluginExportTable) async throws -> String {
        if unreadableDefinitions.contains(object.name) { throw CocoaError(.fileReadNoPermission) }
        switch object.kind {
        case .table: return try await fetchTableDDL(table: object.name, databaseName: object.databaseName)
        case .sequence:
            return sequenceDefinitions["\(object.databaseName).\(object.name)"]
                ?? "CREATE SEQUENCE \(quoteIdentifier(object.name));"
        default:
            return storedDefinitions[object.name]
                ?? "CREATE \(object.kind.rawValue.uppercased()) \(quoteIdentifier(object.name));"
        }
    }

    func fetchSequence(_ object: PluginExportTable) async throws -> PluginSequenceInfo? {
        listedSequences["\(object.databaseName).\(object.name)"]
    }

    func dropStatement(for object: PluginExportTable) -> String? { driverDrops[object.name] }

    func fetchDependentSequences(table: String, databaseName: String) async throws -> [PluginSequenceInfo] {
        if unreadableSequences.contains("\(databaseName).\(table)") { throw PluginObjectSourceError.unsupported(table) }
        return sequences["\(databaseName).\(table)"] ?? []
    }

    func fetchDependentTypes(table: String, databaseName: String) async throws -> [PluginEnumTypeInfo] {
        types["\(databaseName).\(table)"] ?? []
    }

    func fetchIndexDDL(table: String, databaseName: String) async throws -> [String] {
        indexDDL["\(databaseName).\(table)"] ?? []
    }

    func fetchAllForeignKeys(databaseName: String) async throws -> [String: [PluginForeignKeyInfo]] {
        var grouped: [String: [PluginForeignKeyInfo]] = [:]
        for (key, value) in foreignKeys where key.hasPrefix("\(databaseName).") {
            grouped[String(key.dropFirst(databaseName.count + 1))] = value
        }
        return grouped
    }

    func fetchAllColumns(databaseName: String) async throws -> [String: [PluginColumnInfo]] {
        var grouped: [String: [PluginColumnInfo]] = [:]
        for (key, value) in columns where key.hasPrefix("\(databaseName).") {
            grouped[String(key.dropFirst(databaseName.count + 1))] = value
        }
        return grouped
    }
}

private func item(
    _ name: String,
    in container: String,
    kind: PluginExportObjectKind = .table,
    tableType: String? = nil,
    options: [Bool] = [true, true, true]
) -> PluginExportTable {
    PluginExportTable(
        name: name, databaseName: container, tableType: tableType ?? kind.rawValue, optionValues: options, schema: nil,
        kind: kind
    )
}

private func dump(
    _ tables: [PluginExportTable],
    from source: ContainerCatalog
) async throws -> (lines: [String], warnings: [String]) {
    let output = try await SQLExportHarness.shared.dump(tables: tables, dataSource: source)
    return (output.text.components(separatedBy: "\n"), output.result.warnings)
}

private func sameBytes(_ line: String, _ other: String) -> Bool {
    line.utf8.elementsEqual(other.utf8)
}

struct SQLExportContainerScopeTests {
    @Test("An engine whose definitions come back bare names the container with its own statement", arguments: [
        ("MySQL", "USE `sales`;"),
        ("Oracle", "ALTER SESSION SET CURRENT_SCHEMA = \"sales\";"),
        ("Dameng", "SET SCHEMA \"sales\";"),
        ("Teradata", "DATABASE \"sales\";"),
    ])
    func bareDefinitionsFollowTheirContainer(databaseTypeId: String, entry: String) async throws {
        let source = ContainerCatalog(databaseTypeId)
        source.namesSchemaInTables = databaseTypeId != "MySQL"
        let (lines, _) = try await dump(
            [item("v", in: "sales", kind: .view), item("w", in: "audit", kind: .view)], from: source
        )

        let createsSales = try #require(lines.firstIndex { $0.hasPrefix("CREATE VIEW") && $0.contains("v") })
        let createsAudit = try #require(lines.firstIndex { $0.hasPrefix("CREATE VIEW") && $0.contains("w") })
        #expect(lines[..<createsSales].last { $0.hasSuffix("sales\";") || $0.hasSuffix("sales`;") } == entry)
        let auditEntry = entry.replacingOccurrences(of: "sales", with: "audit")
        let entriesBeforeAudit = lines[..<createsAudit].filter { $0 == entry || $0 == auditEntry }
        #expect(entriesBeforeAudit.last == auditEntry)
    }

    @Test("Tables from two MySQL databases are created in their own database")
    func mysqlTablesFollowTheirDatabase() async throws {
        let source = ContainerCatalog("MySQL")
        source.namesSchemaInTables = false
        let (lines, _) = try await dump([item("orders", in: "sales"), item("orders", in: "audit")], from: source)

        let creates = lines.indices.filter { lines[$0] == "CREATE TABLE `orders` (id INTEGER);" }
        let databases = creates.map { create in lines[..<create].last { $0.hasPrefix("USE ") } }
        #expect(creates.count == 2)
        #expect(Set(databases) == ["USE `sales`;", "USE `audit`;"])
        #expect(lines.contains("DROP TABLE IF EXISTS `sales`.`orders`;"))
        #expect(lines.contains("DROP TABLE IF EXISTS `audit`.`orders`;"))
    }

    @Test("A MySQL dump of one database names it nowhere, so it restores under another name")
    func oneMySQLDatabaseStaysMovable() async throws {
        let source = ContainerCatalog("MySQL")
        source.namesSchemaInTables = false
        source.driverDrops = [
            "audit_insert": "DROP TRIGGER `sales`.`audit_insert`", "total": "DROP FUNCTION IF EXISTS `sales`.`total`",
        ]
        let (lines, warnings) = try await dump([
            item("orders", in: "sales"),
            item("recent", in: "sales", kind: .view),
            item("total", in: "sales", kind: .routine, tableType: "function"),
            item("close", in: "sales", kind: .routine, tableType: "procedure"),
            item("audit_insert", in: "sales", kind: .trigger),
            item("nightly", in: "sales", kind: .event),
        ], from: source)

        #expect(!lines.contains { $0.contains("`sales`") })
        #expect(lines.contains("DROP TRIGGER IF EXISTS `audit_insert`;"))
        #expect(lines.contains("DROP FUNCTION IF EXISTS `total`;"))
        #expect(lines.contains("DROP PROCEDURE IF EXISTS `close`;"))
        #expect(lines.contains("DROP EVENT IF EXISTS `nightly`;"))
        #expect(warnings.isEmpty)
    }

    @Test("A dump of two MySQL databases drops each object in its own database")
    func spanningDropsNameTheDatabase() async throws {
        let source = ContainerCatalog("MySQL")
        source.namesSchemaInTables = false
        let (lines, _) = try await dump([
            item("nightly", in: "sales", kind: .event), item("nightly", in: "audit", kind: .event),
            item("audit_insert", in: "sales", kind: .trigger),
            item("total", in: "audit", kind: .routine, tableType: "function"),
        ], from: source)

        #expect(Set(lines.filter { $0.hasPrefix("DROP") }) == [
            "DROP EVENT IF EXISTS `sales`.`nightly`;",
            "DROP EVENT IF EXISTS `audit`.`nightly`;",
            "DROP TRIGGER IF EXISTS `sales`.`audit_insert`;",
            "DROP FUNCTION IF EXISTS `audit`.`total`;",
        ])
    }

    @Test("A SQL Server trigger drop does not stop a first restore")
    func sqlServerTriggerDropIsGuarded() async throws {
        let source = ContainerCatalog("SQL Server")
        source.driverDrops = ["trg": "DROP TRIGGER [sales].[trg]"]
        let (lines, _) = try await dump([item("trg", in: "sales", kind: .trigger)], from: source)
        #expect(lines.filter { $0.hasPrefix("DROP") } == ["DROP TRIGGER IF EXISTS [sales].[trg];"])
    }

    // A bare DROP dropped the table of that name in the restoring session's own schema.
    @Test("An engine whose CREATE TABLE names the schema names it in every other statement of the table", arguments: [
        ("PostgreSQL", "\"sales\".\"orders\""), ("Greenplum", "\"sales\".\"orders\""),
        ("KingbaseES", "\"sales\".\"orders\""), ("Oracle", "\"sales\".\"orders\""),
        ("Dameng", "\"sales\".\"orders\""), ("SQL Server", "[sales].[orders]"),
        ("SAP HANA", "\"sales\".\"orders\""), ("DuckDB", "\"sales\".\"orders\""),
        ("Cassandra", "\"sales\".\"orders\""), ("ClickHouse", "\"sales\".\"orders\""),
    ])
    func oneSchemaIsNamedThroughout(databaseTypeId: String, reference: String) async throws {
        let (lines, warnings) = try await dump([item("orders", in: "sales")], from: ContainerCatalog(databaseTypeId))
        #expect(lines.filter { $0.hasPrefix("DROP TABLE") } == ["DROP TABLE IF EXISTS \(reference);"])
        #expect(lines.contains { $0.hasPrefix("CREATE TABLE \(reference) ") })
        #expect(lines.contains { $0.hasPrefix("INSERT INTO \(reference) ") })
        #expect(warnings.isEmpty)
    }

    @Test("DuckDB leaves its default schema out of a definition, so a dump of that schema does too")
    func duckDBDefaultSchemaStaysBare() async throws {
        let source = ContainerCatalog("DuckDB")
        source.namesSchemaInTables = false
        let (lines, _) = try await dump([item("orders", in: "main")], from: source)
        #expect(lines.contains("DROP TABLE IF EXISTS \"orders\";"))
        #expect(lines.contains { $0.hasPrefix("INSERT INTO \"orders\" ") })
    }

    // The stored text names main nowhere, so its CREATE landed in the restoring session's schema and its DROP in main.
    @Test("A DuckDB dump of two schemas names main in every statement of its tables, views and indexes")
    func duckDBSpanNamesItsDefaultSchema() async throws {
        let source = ContainerCatalog("DuckDB")
        source.storedDefinitions = [
            "orders": "CREATE TABLE orders(id INTEGER PRIMARY KEY);",
            "lines": "CREATE TABLE \"lines\"(id INTEGER, FOREIGN KEY (id) REFERENCES orders(id));",
            "recent": "CREATE VIEW recent AS SELECT * FROM orders;",
        ]
        source.indexDDL = ["main.lines": ["CREATE UNIQUE INDEX \"on\" ON \"lines\"(id)"]]
        let tables = [item("orders", in: "main"), item("lines", in: "main"), item("recent", in: "main", kind: .view)]
        let (lines, _) = try await dump(tables + [item("b", in: "sales")], from: source)

        #expect(lines.contains("CREATE TABLE \"main\".orders(id INTEGER PRIMARY KEY);"))
        #expect(lines.contains(
            "CREATE TABLE \"main\".\"lines\"(id INTEGER, FOREIGN KEY (id) REFERENCES \"main\".orders(id));"
        ))
        #expect(lines.contains("CREATE VIEW \"main\".recent AS SELECT * FROM orders;"))
        #expect(lines.contains("CREATE UNIQUE INDEX \"on\" ON \"main\".\"lines\"(id);"))
        #expect(lines.contains("CREATE TABLE \"sales\".\"b\" (id INTEGER);"))

        let (alone, _) = try await dump(tables, from: source)
        #expect(!alone.contains { $0.contains("\"main\"") })
    }

    // With the source's database left in, a restore into another one dropped the target's table and replaced the source's.
    @Test("A definition that names its database leaves it out, as the dump's DROP and INSERT do", arguments: [
        ("Snowflake", "create or replace TABLE SHOP.sales.orders (id NUMBER)", "create or replace TABLE sales.orders (id NUMBER);"),
        ("Trino", "CREATE TABLE lake.sales.orders (id bigint)", "CREATE TABLE sales.orders (id bigint);"),
        ("Presto", "CREATE TABLE \"lake\".\"sales\".\"orders\" (id bigint)", "CREATE TABLE \"sales\".\"orders\" (id bigint);"),
        ("BigQuery", "CREATE TABLE `shop.sales.orders` (id INT64)", "CREATE TABLE `sales.orders` (id INT64);"),
    ])
    func definitionLeavesOutItsDatabase(databaseTypeId: String, stored: String, written: String) async throws {
        let source = ContainerCatalog(databaseTypeId)
        source.storedDefinitions = ["orders": stored, "recent": stored.replacingOccurrences(of: "TABLE", with: "VIEW")]
        let (lines, _) = try await dump(
            [item("orders", in: "sales"), item("recent", in: "sales", kind: .view)], from: source
        )
        #expect(lines.contains(written))
        #expect(lines.contains(written.replacingOccurrences(of: "TABLE", with: "VIEW")))
    }

    // The driver doubles a backslash while it does not know its session's rule, and reports the literal reading.
    @Test("A Dameng dump declares the backslash rule its own literals follow", arguments: [(true, 1), (false, 0)])
    func damengDeclarationFollowsItsLiterals(doublesBackslashes: Bool, declared: Int) async throws {
        let source = ContainerCatalog("Dameng")
        source.doublesBackslashes = doublesBackslashes
        let (lines, _) = try await dump([item("paths", in: "sales")], from: source)
        #expect(lines.contains("ALTER SESSION SET 'BACKSLASH_ESCAPE' = \(declared);"))
        #expect(lines.contains { $0.contains(doublesBackslashes ? "C:\\\\new" : "C:\\new") })
    }

    @Test("A dump from a flat engine names no container")
    func flatEngineStaysBare() async throws {
        let source = ContainerCatalog("PostgreSQL")
        let (lines, _) = try await dump([item("orders", in: "")], from: source)
        #expect(lines.contains("DROP TABLE IF EXISTS \"orders\";"))
    }

    @Test("Two schemas whose names differ only in Unicode form are each entered")
    func twinContainersAreEachEntered() async throws {
        let (lines, _) = try await dump(
            [item("v", in: composed, kind: .view), item("w", in: decomposed, kind: .view)],
            from: ContainerCatalog("Oracle")
        )
        let creates = lines.filter { $0.hasPrefix("ALTER SESSION") || $0.hasPrefix("CREATE VIEW") }.suffix(4)
        let expected = [
            "ALTER SESSION SET CURRENT_SCHEMA = \"\(composed)\";", "CREATE VIEW \"v\";",
            "ALTER SESSION SET CURRENT_SCHEMA = \"\(decomposed)\";", "CREATE VIEW \"w\";",
        ]
        #expect(creates.count == 4)
        #expect(zip(creates, expected).allSatisfy(sameBytes))
    }

    @Test("Index statements written after the rows go back to their table's database")
    func indexPhaseEntersTheContainer() async throws {
        let source = ContainerCatalog("MySQL")
        source.namesSchemaInTables = false
        source.indexDDL = ["sales.orders": ["CREATE INDEX i ON `orders` (id)"]]
        let (lines, _) = try await dump([item("orders", in: "sales"), item("orders", in: "audit")], from: source)

        let index = try #require(lines.firstIndex(of: "CREATE INDEX i ON `orders` (id);"))
        #expect(lines[..<index].last { $0.hasPrefix("USE ") } == "USE `sales`;")
        #expect(lines.last { $0.hasPrefix("USE ") } == "USE `sales`;")
    }

    @Test("A spanning dump that restores every container says only to create them first", arguments: ["MySQL", "PostgreSQL"])
    func spanWarning(databaseTypeId: String) async throws {
        let (_, warnings) = try await dump(
            [item("a", in: "sales"), item("b", in: "audit")], from: ContainerCatalog(databaseTypeId)
        )
        #expect(warnings == [
            "This export spans 2 databases or schemas. Create them on the target before you restore it.",
        ])
    }

    // Their drivers skip a schema switch they think is already in force, so the dump may not move the session.
    @Test("An engine whose container the dump cannot enter keeps the longer warning", arguments: ["SAP HANA", "StarRocks"])
    func spanWarningWithoutAnEntry(databaseTypeId: String) async throws {
        let (lines, warnings) = try await dump(
            [item("v", in: "sales", kind: .view), item("w", in: "audit", kind: .view)],
            from: ContainerCatalog(databaseTypeId)
        )
        #expect(warnings.count == 1)
        #expect(warnings.first?.contains("restore it into the matching database or schema") == true)
        #expect(!lines.contains { $0.hasPrefix("USE ") || $0.hasPrefix("SET SCHEMA") })
    }
}

struct SQLExportContainerPartTests {
    private func parts(_ body: (SQLExportFileWriter) throws -> Void) throws -> [String] {
        let directory = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let writer = try SQLExportFileWriter(
            destination: directory.appendingPathComponent("dump.sql"), splitSizeMegabytes: 1,
            sessionDeclaration: SQLExportSessionDeclaration(prologue: "PROLOGUE;\n", epilogue: "")
        )
        try body(writer)
        return try writer.commit().map { try String(contentsOf: $0, encoding: .utf8) }
    }

    private let chunk = String(repeating: "x", count: 700 * 1_024)

    @Test("Every part enters the container its first statement belongs to")
    func partsReenterTheContainer() throws {
        let written = try parts { writer in
            writer.enterContainer("USE `sales`;\n")
            try writer.write("A\(chunk);\n")
            try writer.write("B\(chunk);\n")
        }
        #expect(written.count == 2)
        #expect(written.allSatisfy { $0.hasPrefix("PROLOGUE;\nUSE `sales`;\n") })
        #expect(written.allSatisfy { $0.components(separatedBy: "USE ").count == 2 })
    }

    @Test("A container entered where a part ends is written once, at the top of the next")
    func entryAtARotation() throws {
        let written = try parts { writer in
            writer.enterContainer("USE `sales`;\n")
            try writer.write("A\(chunk);\n")
            writer.enterContainer("USE `audit`;\n")
            try writer.write("B\(chunk);\n")
        }
        #expect(written.count == 2)
        #expect(written.first?.contains("audit") == false)
        #expect(written.last?.hasPrefix("PROLOGUE;\nUSE `audit`;\nB") == true)
    }

    @Test("A container already entered is not written again, and one that writes nothing is not written at all")
    func entryIsWrittenOnceAndOnlyWhenUsed() throws {
        let written = try parts { writer in
            writer.enterContainer("USE `sales`;\n")
            try writer.write("A;\n")
            writer.enterContainer("USE `sales`;\n")
            try writer.write("B;\n")
            writer.enterContainer("USE `audit`;\n")
        }
        #expect(written == ["PROLOGUE;\nUSE `sales`;\nA;\nB;\n"])
    }
}

struct SQLExportDependentObjectScopeTests {
    private func sequence(_ name: String, in schema: String) -> PluginSequenceInfo {
        PluginSequenceInfo(name: name, ddl: "CREATE SEQUENCE \"\(schema)\".\"\(name)\";", schema: schema)
    }

    private func dropIfUnused(_ target: String) -> String {
        "DO $tablepro$ BEGIN DROP \(target); EXCEPTION WHEN dependent_objects_still_exist THEN NULL; END $tablepro$;"
    }

    private func createTypeIfMissing(_ definition: String) -> String {
        "DO $tablepro$ BEGIN CREATE TYPE \(definition); EXCEPTION WHEN duplicate_object THEN NULL; END $tablepro$;"
    }

    @Test("Two schemas' sequences and enum types of one name are each dropped and created, in their own schema")
    func sameNamedDependentsOfTwoSchemas() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [sequence("counter", in: "sales")], "audit.b": [sequence("counter", in: "audit")]]
        source.types = [
            "sales.a": [PluginEnumTypeInfo(name: "status", labels: ["new"], schema: "sales")],
            "audit.b": [PluginEnumTypeInfo(name: "status", labels: ["old"], schema: "audit")],
        ]
        let (lines, _) = try await dump([item("a", in: "sales"), item("b", in: "audit")], from: source)

        for schema in ["sales", "audit"] {
            #expect(lines.filter { $0 == dropIfUnused("SEQUENCE IF EXISTS \"\(schema)\".\"counter\"") }.count == 1)
            #expect(lines.filter { $0 == "CREATE SEQUENCE \"\(schema)\".\"counter\";" }.count == 1)
        }
        #expect(lines.filter { $0.contains("CREATE TYPE") } == [
            createTypeIfMissing("\"sales\".\"status\" AS ENUM ('new')"),
            createTypeIfMissing("\"audit\".\"status\" AS ENUM ('old')"),
        ])
    }

    // DROP TYPE ... CASCADE takes the column, with its data, out of every table the dump does not write back.
    @Test("A type nobody ticked is replaced only where nothing else holds it, after the exported tables are gone")
    func untickedTypeNeverCascades() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.supportsCascadeDrop = true
        source.types = ["sales.a": [PluginEnumTypeInfo(name: "status", labels: ["new"], schema: "sales")]]
        let (lines, _) = try await dump([item("a", in: "sales")], from: source)

        #expect(lines.filter { $0.contains("DROP ") || $0.contains("CREATE TYPE") } == [
            "DROP TABLE IF EXISTS \"sales\".\"a\" CASCADE;",
            dropIfUnused("TYPE IF EXISTS \"sales\".\"status\""),
            createTypeIfMissing("\"sales\".\"status\" AS ENUM ('new')"),
        ])

        let (kept, _) = try await dump([item("a", in: "sales", options: [true, false, true])], from: source)
        #expect(!kept.contains { $0.contains("DROP ") })
    }

    // A sequence's CASCADE would take the default of every table that reads it, rows and all.
    @Test("A type ticked with Drop keeps its CASCADE; a ticked sequence is dropped only where nothing reads it")
    func tickedDependentsCascade() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.supportsCascadeDrop = true
        source.sequences = ["sales.a": [sequence("counter", in: "sales")]]
        source.sequenceDefinitions = ["sales.counter": "CREATE SEQUENCE \"sales\".\"counter\";"]
        source.types = ["sales.a": [PluginEnumTypeInfo(name: "status", labels: ["new"], schema: "sales")]]
        let (lines, _) = try await dump([
            item("a", in: "sales"), item("status", in: "sales", kind: .userType), item("counter", in: "sales", kind: .sequence),
        ], from: source)

        #expect(lines.contains("DROP TYPE IF EXISTS \"sales\".\"status\" CASCADE;"))
        #expect(lines.filter { $0.contains("DROP SEQUENCE") } == [dropIfUnused("SEQUENCE IF EXISTS \"sales\".\"counter\"")])
        #expect(lines.filter { $0.hasPrefix("CREATE SEQUENCE") } == ["CREATE SEQUENCE \"sales\".\"counter\";"])
    }

    @Test("A type is created only where it is missing, however its labels are spelled", arguments: [
        ("PostgreSQL", "$tablepro$", "DO $tablepro1$ BEGIN CREATE TYPE \"shared\".\"status\" AS ENUM ('$tablepro$'); "
            + "EXCEPTION WHEN duplicate_object THEN NULL; END $tablepro1$;"),
        ("CockroachDB", "new", "CREATE TYPE IF NOT EXISTS \"shared\".\"status\" AS ENUM ('new');"),
    ])
    func typeIsCreatedIfMissing(databaseTypeId: String, label: String, statement: String) async throws {
        let source = ContainerCatalog(databaseTypeId)
        source.types = ["sales.a": [PluginEnumTypeInfo(name: "status", labels: [label], schema: "shared")]]
        let (lines, _) = try await dump([item("a", in: "sales")], from: source)
        #expect(lines.contains(statement))
        #expect(!lines.contains { $0.hasPrefix("DROP TYPE") })
    }

    @Test("An engine with no DO block keeps a type it cannot drop safely")
    func noAnonymousBlockNoTypeDrop() async throws {
        let source = ContainerCatalog("CockroachDB")
        source.types = ["sales.a": [PluginEnumTypeInfo(name: "status", labels: ["new"], schema: "sales")]]
        let (lines, _) = try await dump([item("a", in: "sales")], from: source)
        #expect(lines.filter { $0.contains("DROP ") } == ["DROP TABLE IF EXISTS \"sales\".\"a\";"])
    }

    @Test("A sequence two tables of one schema use is created once")
    func sharedDependentIsCreatedOnce() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = [
            "sales.a": [sequence("counter", in: "sales")], "sales.b": [sequence("counter", in: "sales")],
        ]
        let (lines, _) = try await dump([item("a", in: "sales"), item("b", in: "sales")], from: source)
        #expect(lines.filter { $0.hasPrefix("CREATE SEQUENCE") }.count == 1)
    }

    @Test("A ticked sequence a table also uses is created once, and another schema's of the same name still is")
    func tickedSequenceIsCreatedOnce() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [sequence("counter", in: "sales")]]
        // Qualified, as PostgreSQLCatalogExport.fetchSequences writes them.
        source.sequenceDefinitions = [
            "sales.counter": "CREATE SEQUENCE \"sales\".\"counter\";", "audit.counter": "CREATE SEQUENCE \"audit\".\"counter\";",
        ]
        let (lines, _) = try await dump([
            item("a", in: "sales"),
            item("counter", in: "sales", kind: .sequence),
            item("counter", in: "audit", kind: .sequence),
        ], from: source)

        #expect(lines.filter { $0.hasPrefix("CREATE SEQUENCE") }.sorted() == [
            "CREATE SEQUENCE \"audit\".\"counter\";", "CREATE SEQUENCE \"sales\".\"counter\";",
        ])
    }

    private func identity(
        of owner: String,
        in schema: String,
        position: PluginSequencePosition? = PluginSequencePosition(lastValue: 2, isCalled: true),
        reading columns: [String] = ["id"]
    ) -> PluginSequenceInfo {
        PluginSequenceInfo(
            name: "\(owner)_id_seq", ddl: "CREATE SEQUENCE \"\(schema)\".\"\(owner)_id_seq\";", ownedByTable: owner,
            ownedByColumn: "id", schema: schema, isIdentity: true, readingColumns: columns, position: position
        )
    }

    private func blockLines(_ lines: [String], containing text: String) -> [String] {
        guard let index = lines.firstIndex(where: { $0.contains(text) }),
              let start = lines[...index].lastIndex(where: { $0.hasPrefix("DO ") }),
              let end = lines[index...].firstIndex(where: { $0.hasPrefix("END ") || $0 == "END" }) else { return [] }
        return Array(lines[start...end])
    }

    @Test("An identity sequence another table's default reads comes from its owner's DDL, which is written first")
    func readerOfAnIdentityFollowsItsOwner() async throws {
        let source = ContainerCatalog("PostgreSQL")
        let allocator = identity(of: "allocator", in: "a")
        source.sequences = ["a.allocator": [allocator], "b.idref": [allocator]]
        let (lines, warnings) = try await dump([item("idref", in: "b"), item("allocator", in: "a")], from: source)

        #expect(!warnings.contains { $0.contains("identity sequences") })
        #expect(!lines.contains { $0.contains("SEQUENCE") && $0.contains("allocator_id_seq") && !$0.hasPrefix("--") })
        let owner = try #require(lines.firstIndex(of: "-- Table: allocator"))
        let reader = try #require(lines.firstIndex(of: "-- Table: idref"))
        #expect(owner < reader)
        let block = blockLines(lines, containing: "FOR tp_schema")
        #expect(block.contains { $0.contains("VALUES ('a', 'allocator', 'id'), ('b', 'idref', 'id')") })
        #expect(block.contains("        AND d.refobjid = tp_owner AND a.attname = 'id'"))
        #expect(lines.filter { $0.hasPrefix("DO ") }.count == 1)
        #expect(!lines.contains { $0.hasPrefix("SELECT pg_catalog.setval") })
    }

    @Test("Two tables whose defaults read each other's identity sequences are written as listed, with a warning")
    func identityReadersInACycleWarn() async throws {
        let source = ContainerCatalog("PostgreSQL")
        let (p, q) = (identity(of: "p", in: "s"), identity(of: "q", in: "s"))
        source.sequences = ["s.p": [p, q], "s.q": [q, p]]
        let (lines, warnings) = try await dump([item("p", in: "s"), item("q", in: "s")], from: source)

        #expect(warnings.contains { $0.contains("read each other's identity sequences") })
        #expect(lines.contains { $0.hasPrefix("-- Warning: ") && $0.contains("read each other's identity sequences") })
        #expect(try #require(lines.firstIndex(of: "-- Table: p")) < #require(lines.firstIndex(of: "-- Table: q")))
    }

    // The owner's foreign key to its reader is written after the rows, so it orders nothing.
    @Test("An identity's owner with a foreign key to its reader is still created first, with no warning")
    func ownerReferencingItsReaderIsCreatedFirst() async throws {
        let source = ContainerCatalog("PostgreSQL")
        let allocator = identity(of: "allocator", in: "s")
        source.sequences = ["s.allocator": [allocator], "s.reader": [allocator]]
        source.foreignKeys["s.allocator"] = [PluginForeignKeyInfo(
            name: "allocator_reader_fk", column: "reader_id", referencedTable: "reader", referencedColumn: "id",
            referencedSchema: "s"
        )]
        let (lines, warnings) = try await dump([item("reader", in: "s"), item("allocator", in: "s")], from: source)

        #expect(warnings.isEmpty)
        #expect(!lines.contains { $0.hasPrefix("-- Warning: ") })
        #expect(try #require(lines.firstIndex(of: "-- Table: allocator")) < #require(lines.firstIndex(of: "-- Table: reader")))
        #expect(lines.contains { $0.hasPrefix("ALTER TABLE") && $0.contains("allocator_reader_fk") })
    }

    @Test("A MySQL dump creates its routines before the views that call them; PostgreSQL keeps views first",
          arguments: [("MySQL", true), ("MariaDB", true), ("PostgreSQL", false)])
    func routinesPrecedeViewsOnMySQL(databaseTypeId: String, routinesFirst: Bool) async throws {
        let source = ContainerCatalog(databaseTypeId)
        let (lines, _) = try await dump(
            [item("a_view", in: "sales", kind: .view), item("z_func", in: "sales", kind: .routine)], from: source
        )
        let view = try #require(lines.firstIndex { $0.hasPrefix("CREATE VIEW") })
        let routine = try #require(lines.firstIndex { $0.hasPrefix("CREATE ROUTINE") })
        #expect((routine < view) == routinesFirst)
    }

    @Test("A sequence a table reads is created where it is missing and set in the same step")
    func readSequenceIsCreatedWhereMissing() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [PluginSequenceInfo(
            name: "counter", ddl: "CREATE SEQUENCE \"sales\".\"counter\" START WITH 5;", schema: "sales",
            readingColumns: ["n"], position: PluginSequencePosition(lastValue: 140, isCalled: false)
        )]]
        let (lines, _) = try await dump([item("a", in: "sales")], from: source)

        #expect(blockLines(lines, containing: "CREATE SEQUENCE") == [
            "DO $tablepro$ BEGIN",
            "CREATE SEQUENCE \"sales\".\"counter\" START WITH 5;",
            "PERFORM pg_catalog.setval('\"sales\".\"counter\"', 140, false);",
            "EXCEPTION WHEN duplicate_table THEN",
            "IF (SELECT c.relkind FROM pg_catalog.pg_class c WHERE c.oid OPERATOR(pg_catalog.=) "
                + "'\"sales\".\"counter\"'::pg_catalog.regclass) OPERATOR(pg_catalog.<>) 'S' THEN RAISE; END IF;",
            "END $tablepro$;",
        ])
        let settle = blockLines(lines, containing: "FOR tp_schema")
        #expect(settle.contains { $0.contains("WHERE n.nspname = 'sales' AND c.relname = 'counter' AND c.relkind = 'S';") })
        #expect(settle.contains("      tp_key := 140;"))
        #expect(settle.contains("  tp_tied pg_catalog.bool := true;"))
        #expect(settle.contains { $0.contains("VALUES ('sales', 'a', 'n')") })
    }

    @Test("A table loaded as data alone settles the sequences its columns read, and creates none")
    func dataAloneSettlesItsSequences() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [identity(of: "a", in: "sales")]]
        source.columns["sales.a"] = [PluginColumnInfo(name: "id", dataType: "integer", identityKind: .always)]
        let (lines, _) = try await dump([item("a", in: "sales", options: [false, false, true])], from: source)

        #expect(!lines.contains { $0.contains("CREATE SEQUENCE") })
        let settle = blockLines(lines, containing: "FOR tp_schema")
        #expect(settle.contains { $0.contains("VALUES ('sales', 'a', 'id')") })
        // Only the target's own tie to the sequence lets the source's position move it.
        #expect(settle.contains("  tp_tied pg_catalog.bool := false;"))
        #expect(!lines.contains { $0.hasPrefix("SELECT pg_catalog.setval") })
    }

    @Test("A table loaded as data alone warns when its sequences could not be read")
    func dataAloneWarnsOfAnUnreadSequence() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.unreadableSequences = ["sales.a"]
        let (lines, warnings) = try await dump([item("a", in: "sales", options: [false, false, true])], from: source)

        #expect(lines.contains { $0.hasPrefix("-- Warning: failed to fetch dependent sequences for a") })
        #expect(warnings == ["Could not read the sequences a reads, so they may stay behind its restored keys."])
    }

    @Test("A chosen identity sequence is never dropped or created: its owner's DDL makes it, and its position is settled")
    func chosenIdentitySequenceIsLeftToItsOwner() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.listedSequences["sales.a_id_seq"] = identity(
            of: "a", in: "sales", position: PluginSequencePosition(lastValue: 1_001, isCalled: false), reading: []
        )
        source.sequenceDefinitions["sales.a_id_seq"] = "-- \"sales\".\"a_id_seq\" is the identity sequence of \"sales\".\"a\"."
        let (lines, _) = try await dump([item("a_id_seq", in: "sales", kind: .sequence)], from: source)

        #expect(!lines.contains { $0.contains("DROP") || $0.contains("CREATE SEQUENCE") })
        let settle = blockLines(lines, containing: "tp_owner FROM pg_class")
        #expect(settle.contains("    WHERE n.nspname = 'sales' AND c.relname = 'a';"))
        #expect(settle.contains("      tp_key := 1001;"))
    }

    @Test("A sequence the source could not place and no loaded row reads is left where the target has it")
    func unplacedSequenceIsNotSettled() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [identity(of: "a", in: "sales", position: nil)]]
        let (lines, _) = try await dump([item("a", in: "sales", options: [true, true, false])], from: source)
        #expect(!lines.contains { $0.contains("tp_seq") })
    }

    // A source on the older reads names no schema, and its definitions name none either.
    @Test("A dependent without a schema is dropped and created bare")
    func dependentWithoutSchemaStaysBare() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.sequences = ["sales.a": [PluginSequenceInfo(name: "counter", ddl: "CREATE SEQUENCE \"counter\";")]]
        source.types = ["sales.a": [PluginEnumTypeInfo(name: "status", labels: ["new"])]]
        let (lines, _) = try await dump([item("a", in: "sales")], from: source)
        #expect(lines.contains(dropIfUnused("SEQUENCE IF EXISTS \"counter\"")))
        #expect(lines.contains("CREATE SEQUENCE \"counter\";"))
        #expect(lines.contains(dropIfUnused("TYPE IF EXISTS \"status\"")))
        #expect(lines.contains(createTypeIfMissing("\"status\" AS ENUM ('new')")))
    }

    @Test("A definition that cannot be read gets neither its DROP nor its CREATE, only the warning", arguments: [
        ("MySQL", PluginExportObjectKind.view),
        ("PostgreSQL", PluginExportObjectKind.table),
        ("PostgreSQL", PluginExportObjectKind.sequence),
    ])
    func unreadableDefinitionIsNotDropped(databaseTypeId: String, kind: PluginExportObjectKind) async throws {
        let source = ContainerCatalog(databaseTypeId)
        source.unreadableDefinitions = ["refused"]
        let (lines, _) = try await dump([item("refused", in: "sales", kind: kind), item("kept", in: "sales", kind: kind)], from: source)
        // A PostgreSQL sequence's DROP sits in a block that spares one another table still reads.
        func drops(_ name: String) -> Bool {
            lines.contains { ($0.hasPrefix("DROP") || $0.hasPrefix("DO ")) && $0.contains("DROP") && $0.contains(name) }
        }

        #expect(!drops("refused"))
        #expect(!lines.contains { $0.hasPrefix("CREATE") && $0.contains("refused") })
        #expect(lines.contains { $0.hasPrefix("-- Warning") && $0.contains("refused") })
        #expect(drops("kept"))
    }

    @Test("A table whose definition cannot be read gets none of its rows, indexes, keys or sequences; one loaded as data alone keeps its rows")
    func unreadableTableWritesNothingOfItsOwn() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.unreadableDefinitions = ["refused"]
        for table in ["refused", "kept"] {
            source.columns["sales.\(table)"] = [PluginColumnInfo(name: "id", dataType: "integer", identityKind: .byDefault)]
            source.indexDDL["sales.\(table)"] = ["CREATE INDEX \"\(table)_idx\" ON \"sales\".\"\(table)\" (id);"]
            source.foreignKeys["sales.\(table)"] = [PluginForeignKeyInfo(
                name: "\(table)_fk", column: "id", referencedTable: "parent", referencedColumn: "id", referencedDatabase: nil
            )]
            source.sequences["sales.\(table)"] = [sequence("\(table)_counter", in: "sales")]
        }
        let (lines, _) = try await dump([item("refused", in: "sales"), item("kept", in: "sales")], from: source)

        #expect(!lines.contains { $0.contains("refused") && !$0.hasPrefix("--") })
        for prefix in ["INSERT INTO", "CREATE INDEX", "ALTER TABLE", "CREATE SEQUENCE", "SELECT pg_catalog.setval"] {
            #expect(lines.contains { $0.hasPrefix(prefix) && $0.contains("kept") }, "\(prefix)")
        }

        let (dataOnly, _) = try await dump([item("refused", in: "sales", options: [false, false, true])], from: source)
        #expect(dataOnly.contains { $0.hasPrefix("INSERT INTO") && $0.contains("refused") })
    }

    // A table's DROP takes its triggers with it, and nothing could create this one again.
    @Test("A table whose chosen trigger cannot be read is left out whole, with every trigger it holds, whatever its options")
    func unreadableTriggerLeavesItsTableOut() async throws {
        let source = ContainerCatalog("SQL Server")
        source.unreadableDefinitions = ["audit"]
        func trigger(_ name: String) -> PluginExportTable {
            PluginExportTable(
                name: name, databaseName: "sales", tableType: "trigger", optionValues: [true, true, true], schema: nil,
                kind: .trigger, parentTable: "orders"
            )
        }
        func written(_ lines: [String], _ name: String) -> Bool {
            lines.contains { $0.contains("[\(name)]") && !$0.hasPrefix("--") }
        }
        let (lines, warnings) = try await dump([item("orders", in: "sales"), trigger("audit"), trigger("logged")], from: source)

        #expect(!written(lines, "orders"))
        #expect(!written(lines, "logged"))
        #expect(lines.contains { $0.hasPrefix("-- Warning") && $0.contains("orders") && $0.contains("audit") })
        #expect(warnings.contains { $0.contains("orders") })

        let (readable, _) = try await dump([item("orders", in: "sales"), trigger("logged")], from: source)
        #expect(readable.contains { $0.hasPrefix("DROP TABLE") && $0.contains("[orders]") })
        #expect(written(readable, "logged"))

        for options in [[true, false, true], [false, true, false], [false, false, true]] {
            let (other, _) = try await dump([item("orders", in: "sales", options: options), trigger("audit")], from: source)
            #expect(!written(other, "orders"), "\(options)")
        }

        source.unreadableDefinitions = ["orders"]
        let (unreadableTable, _) = try await dump([item("orders", in: "sales"), trigger("logged")], from: source)
        #expect(!written(unreadableTable, "logged"))
    }

    // CASCADE on the type takes the column, and its rows, out of the table the dump keeps as it stands.
    @Test("A chosen type is replaced only where nothing holds it when a table the dump leaves out may use it")
    func skippedTableKeepsItsTypeColumn() async throws {
        let source = ContainerCatalog("PostgreSQL")
        source.supportsCascadeDrop = true
        source.unreadableDefinitions = ["orders"]
        source.storedDefinitions = ["status": "CREATE TYPE \"sales\".\"status\" AS ENUM ('new');"]
        let (lines, _) = try await dump([item("orders", in: "sales"), item("status", in: "sales", kind: .userType)], from: source)

        #expect(!lines.contains("DROP TYPE IF EXISTS \"sales\".\"status\" CASCADE;"))
        #expect(lines.contains(dropIfUnused("TYPE IF EXISTS \"sales\".\"status\"")))
        #expect(lines.contains(createTypeIfMissing("\"sales\".\"status\" AS ENUM ('new')")))
    }

    @Test("A container none of whose definitions could be read is never entered")
    func unreadableContainerIsNotEntered() async throws {
        let source = ContainerCatalog("MySQL")
        source.unreadableDefinitions = ["refused", "gone"]
        let (lines, _) = try await dump([
            item("v", in: "a", kind: .view), item("refused", in: "b", kind: .view), item("gone", in: "b"),
        ], from: source)

        #expect(lines.contains("USE `a`;"))
        #expect(!lines.contains("USE `b`;"))
    }

    @Test("A period inside a schema or table name keeps the two tables apart")
    func periodsInNamesAreTwoTables() async throws {
        let source = ContainerCatalog("PostgreSQL")
        let (lines, _) = try await dump([item("c", in: "a.b"), item("b.c", in: "a")], from: source)
        #expect(lines.filter { $0.hasPrefix("CREATE TABLE") }.sorted() == [
            "CREATE TABLE \"a\".\"b.c\" (id INTEGER);",
            "CREATE TABLE \"a.b\".\"c\" (id INTEGER);",
        ])
    }
}
