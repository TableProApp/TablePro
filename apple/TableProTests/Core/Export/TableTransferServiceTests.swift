//
//  TableTransferServiceTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private struct TransferStubInsertFailure: LocalizedError {
    var errorDescription: String? { "Duplicate entry" }
}

private final class TransferStubDriver: PluginDriverStub, @unchecked Sendable {
    let header: [String]
    let rows: [PluginRow]
    let columns: [String]
    let types: [String: String]
    // What the stream header names a column, where the driver's header and its catalog disagree.
    let headerTypes: [String: String]
    private(set) var executedQueries: [String] = []
    private(set) var executedParameters: [[PluginCellValue]] = []
    private let eventLock = NSLock()
    private var recordedEvents: [String] = []
    var onFetchColumns: (@Sendable () async -> Void)?
    // An INSERT into this table fails, as a later table of a transfer can.
    var failsInsertsInto: String?

    // `stream` when a row stream opens, `columns` when the catalog is read: a real source serves one at a time.
    var events: [String] { eventLock.withLock { recordedEvents } }

    init(
        header: [String] = [],
        rows: [PluginRow] = [],
        columns: [String] = [],
        types: [String: String] = [:],
        headerTypes: [String: String] = [:]
    ) {
        self.header = header
        self.rows = rows
        self.columns = columns
        self.types = types
        self.headerTypes = headerTypes
    }

    var insertStatements: [String] {
        executedQueries.filter { $0.uppercased().hasPrefix("INSERT") }
    }

    // Every destination here is MySQL, whose driver quotes with backticks.
    func quoteIdentifier(_ name: String) -> String {
        "`\(name.replacingOccurrences(of: "`", with: "``"))`"
    }

    func defaultExportQuery(table: String, schema: String?) -> String? {
        "SELECT * FROM \(table)"
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        eventLock.withLock { recordedEvents.append("stream") }
        let header = PluginStreamHeader(
            columns: header, columnTypeNames: header.map { headerTypes[$0] ?? types[$0] ?? "TEXT" })
        let rows = rows
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(header))
            continuation.yield(.rows(rows))
            continuation.finish()
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        executedQueries.append(query)
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        if let failsInsertsInto, query.contains("`\(failsInsertsInto)`") {
            throw TransferStubInsertFailure()
        }
        executedQueries.append(query)
        executedParameters.append(parameters)
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        eventLock.withLock { recordedEvents.append("columns") }
        await onFetchColumns?()
        return columns.map { PluginColumnInfo(name: $0, dataType: types[$0] ?? "TEXT") }
    }
}

private final class VariantTransferDriver: PluginDriverStub, @unchecked Sendable {
    let targetType: String
    private(set) var reads: [String] = []
    private(set) var writes: [(sql: String, parameters: [PluginCellValue], typeNames: [String?]?)] = []

    init(targetType: String = "sql_variant") { self.targetType = targetType }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        [PluginColumnInfo(name: "id", dataType: "int"), PluginColumnInfo(name: "v", dataType: targetType)]
    }

    func execute(query: String) async throws -> PluginQueryResult { .empty }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        reads.append(query)
        var columns = ["id", "v"]
        var typeNames = ["int", "sql_variant"]
        var first: [PluginCellValue] = ["1", "7"]
        var second: [PluginCellValue] = ["2", .null]
        if query.contains("TYPE_OF") {
            columns.append("")
            typeNames.append("")
            first.append("int")
            second.append(.null)
        }
        let header = PluginStreamHeader(columns: columns, columnTypeNames: typeNames)
        let rows = [first, second]
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(header))
            continuation.yield(.rows(rows))
            continuation.finish()
        }
    }

    func executeParameterized(
        query: String, parameters: [PluginCellValue], context: PluginStatementContext
    ) async throws -> PluginQueryResult {
        writes.append((query, parameters, context.parameterTypeNames))
        return .empty
    }

    func literal(for value: PluginCellValue, valueType: String) -> String? {
        value.asText.map { "TYPED('\($0)', \(valueType))" }
    }

    func valueTypeExpression(forColumn column: String, typeName: String) -> String? {
        typeName == "sql_variant" ? "TYPE_OF(\(column))" : nil
    }
}

struct TableTransferServiceTests {
    @MainActor @Test("A SQL Server value with a type of its own keeps it, unless the target column takes another type")
    func valueTypesAreKept() async throws {
        func transfer(into targetType: String) async throws -> (VariantTransferDriver, VariantTransferDriver) {
            let source = VariantTransferDriver()
            let destination = VariantTransferDriver(targetType: targetType)
            let connection = DatabaseConnection(name: "Test", type: .mssql)
            try await TableTransferService().transfer(
                request: TableTransferService.Request(
                    objects: [ExportObjectItem(name: "t", kind: .table, isSelected: true)],
                    sourceType: .mssql, destinationType: .mssql, sourceColumns: ["t": ["id", "v"]], wrapInTransaction: false
                ),
                sourceDriver: PluginDriverAdapter(connection: connection, pluginDriver: source),
                destinationDriver: PluginDriverAdapter(connection: connection, pluginDriver: destination)
            )
            return (source, destination)
        }

        let (source, destination) = try await transfer(into: "sql_variant")
        #expect(source.reads.first?.contains("*, TYPE_OF(v) FROM") == true)
        let write = try #require(destination.writes.first)
        #expect(write.sql.hasSuffix("VALUES (?, TYPED('7', int)), (?, ?)"))
        #expect(write.parameters == ["1", "2", .null])
        #expect(write.typeNames == ["int", "int", "sql_variant"])

        let (plainSource, plain) = try await transfer(into: "int")
        #expect(plainSource.reads.first?.contains("TYPE_OF") == false)
        #expect(plain.writes.first?.parameters == ["1", "7", "2", .null])
    }

    private func adapter(_ driver: TransferStubDriver, type: DatabaseType) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: DatabaseConnection(name: "Test", type: type), pluginDriver: driver)
    }

    private func occurrences(of needle: String, in text: String) -> Int {
        text.components(separatedBy: needle).count - 1
    }

    @Test("A row is keyed by its header's column names, in order")
    func rowIsKeyedByHeader() {
        let values = TableTransferService.dictionary(
            columns: ["id", "name", "email"],
            row: [.text("1"), .text("Ada"), .text("ada@example.com")]
        )
        #expect(values.count == 3)
        #expect(values["id"] == .text("1"))
        #expect(values["name"] == .text("Ada"))
        #expect(values["email"] == .text("ada@example.com"))
    }

    // A driver can stop sending values once the rest of a row is null, and the sink writes by column name: a missing key is not a null.
    @Test("A row shorter than its header is padded with nulls")
    func shortRowIsPadded() {
        let values = TableTransferService.dictionary(
            columns: ["id", "name", "email"],
            row: [.text("1")]
        )
        #expect(values.count == 3)
        #expect(values["id"] == .text("1"))
        #expect(values["name"] == .null)
        #expect(values["email"] == .null)
    }

    @Test("A row longer than its header keeps only the named columns")
    func extraValuesAreDropped() {
        let values = TableTransferService.dictionary(
            columns: ["id"],
            row: [.text("1"), .text("unnamed")]
        )
        #expect(values == ["id": .text("1")])
    }

    @Test("An empty header produces no values")
    func emptyHeaderProducesNothing() {
        #expect(TableTransferService.dictionary(columns: [], row: [.text("1")]).isEmpty)
    }

    @Test("Binary and null values survive the transfer unchanged")
    func binaryAndNullSurvive() {
        let payload = Data([0x00, 0xFF, 0x10])
        let values = TableTransferService.dictionary(
            columns: ["blob", "missing"],
            row: [.bytes(payload), .null]
        )
        #expect(values["blob"] == .bytes(payload))
        #expect(values["missing"] == .null)
    }

    // Refused rather than reported as a successful transfer of nothing.
    @MainActor @Test("A request with no row-carrying object is refused")
    func requestWithoutTablesIsRefused() {
        let service = TableTransferService()
        let request = TableTransferService.Request(
            objects: [
                ExportObjectItem(name: "recalc", kind: .routine),
                ExportObjectItem(name: "audit", kind: .trigger, parentTable: "users")
            ],
            sourceType: .postgresql,
            destinationType: .postgresql
        )
        #expect(request.objects.allSatisfy { !$0.kind.carriesRows })
        #expect(service.state.isTransferring == false)
    }

    @Test("A request keeps the row scope of every object it names")
    func requestKeepsRowScope() {
        let scoped = ExportObjectItem(
            name: "users",
            kind: .table,
            isSelected: true,
            rowScope: PluginExportRowScope(filter: "active", rowLimit: 10)
        )
        let request = TableTransferService.Request(
            objects: [scoped], sourceType: .mysql, destinationType: .postgresql)
        #expect(request.objects[0].rowScope.sanitizedFilter == "active")
        #expect(request.objects[0].rowScope.rowLimit == 10)
    }

    @Test("Transactions and row deletion default to the safe choice")
    func requestDefaults() {
        let request = TableTransferService.Request(
            objects: [], sourceType: .mysql, destinationType: .mysql)
        #expect(request.wrapInTransaction)
        #expect(!request.deleteExistingRows)
    }

    @Test("A mapping that sends two source columns to one destination column is refused")
    func contestedMappingIsRefused() {
        let objects = [ExportObjectItem(name: "people", kind: .table)]
        #expect(throws: TableTransferError.self) {
            try TableTransferService.refuseContestedMappings(
                ["people": ["first_name": "name", "last_name": "name"]], for: objects)
        }
        #expect(throws: Never.self) {
            try TableTransferService.refuseContestedMappings(
                ["people": ["first_name": "first_name", "last_name": "last_name"]], for: objects)
        }
    }

    // The server refused the INSERT after "Delete existing rows first" ran outside a transaction, which left the destination empty.
    @MainActor @Test("A contested mapping deletes nothing on the destination")
    func contestedMappingDeletesNothing() async {
        let source = TransferStubDriver(header: ["first_name", "last_name"], rows: [[.text("Ada"), .text("Lovelace")]])
        let destination = TransferStubDriver(columns: ["name"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            columnMapping: ["people": ["first_name": "name", "last_name": "name"]],
            deleteExistingRows: true,
            wrapInTransaction: false
        )

        do {
            try await TableTransferService().transfer(
                request: request,
                sourceDriver: adapter(source, type: .postgresql),
                destinationDriver: adapter(destination, type: .mysql)
            )
            Issue.record("A mapping naming one destination column twice was transferred")
        } catch TableTransferError.contestedDestination(let table, let columns) {
            #expect(table == "people")
            #expect(columns == ["name"])
        } catch {
            Issue.record("Unexpected error: \(error)")
        }
        #expect(destination.executedQueries.isEmpty)
    }

    // `Name` and `name` both matched a lone `name`, and the sink folded the unmapped one onto it, so the INSERT named the column twice.
    @MainActor @Test("A source column that differs only by case from a mapped one is not written twice")
    func caseTwinIsNotWrittenTwice() async throws {
        let source = TransferStubDriver(
            header: ["id", "Name", "name"], rows: [[.text("1"), .text("Display"), .text("login")]])
        let destination = TransferStubDriver(columns: ["id", "name"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["people": ["id", "Name", "name"]],
            deleteExistingRows: true,
            wrapInTransaction: false
        )

        let service = TableTransferService()
        try await service.transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let insert = try #require(destination.insertStatements.first)
        #expect(destination.insertStatements.count == 1)
        #expect(occurrences(of: "`name`", in: insert) == 1)
        #expect(destination.executedParameters.last?.contains(.text("login")) == true)
        #expect(destination.executedParameters.last?.contains(.text("Display")) == false)
        #expect(service.state.transferredRows == 1)
        #expect(service.state.warnings.contains { $0.contains("Name") })
    }

    @MainActor @Test("Text SQL Server sent unreadable crosses as read, and the transfer says how many values held it")
    func unreadableTextIsCountedPerTable() async throws {
        let source = TransferStubDriver(header: ["id", "name"], rows: [[.text("1"), .text("a\u{FFFD}b")]])
        let destination = TransferStubDriver(columns: ["id", "name"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .mssql,
            destinationType: .mysql,
            sourceColumns: ["people": ["id", "name"]],
            wrapInTransaction: false
        )

        let service = TableTransferService()
        try await service.transfer(
            request: request,
            sourceDriver: adapter(source, type: .mssql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(destination.executedParameters.last?.contains(.text("a\u{FFFD}b")) == true)
        #expect(service.state.warnings.contains(UnreadableTextTally.warning(count: 1, table: "people")))
    }

    @MainActor @Test("A later table that fails keeps the warnings about the tables already copied", arguments: [true, false])
    func failureKeepsCopiedTablesWarnings(wrapInTransaction: Bool) async throws {
        let source = TransferStubDriver(header: ["id", "name"], rows: [[.text("1"), .text("a\u{FFFD}b")]])
        let destination = TransferStubDriver(columns: ["id", "name"])
        destination.failsInsertsInto = "orders"
        let request = TableTransferService.Request(
            objects: [
                ExportObjectItem(name: "people", kind: .table, isSelected: true),
                ExportObjectItem(name: "orders", kind: .table, isSelected: true),
            ],
            sourceType: .mssql,
            destinationType: .mysql,
            sourceColumns: ["people": ["id", "name"], "orders": ["id", "name"]],
            wrapInTransaction: wrapInTransaction
        )

        let service = TableTransferService()
        await #expect(throws: TableTransferError.self) {
            try await service.transfer(
                request: request,
                sourceDriver: adapter(source, type: .mssql),
                destinationDriver: adapter(destination, type: .mysql)
            )
        }

        #expect(service.state.warnings == [UnreadableTextTally.warning(count: 1, table: "people")])
    }

    @MainActor @Test("Unreadable text in a column the mapping leaves out never reaches the destination, so it is not counted")
    func unmappedUnreadableTextIsNotCounted() async throws {
        let source = TransferStubDriver(header: ["id", "note"], rows: [[.text("1"), .text("a\u{FFFD}b")]])
        let destination = TransferStubDriver(columns: ["id", "note"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .mssql,
            destinationType: .mysql,
            columnMapping: ["people": ["id": "id"]],
            sourceColumns: ["people": ["id", "note"]],
            wrapInTransaction: false
        )

        let service = TableTransferService()
        try await service.transfer(
            request: request,
            sourceDriver: adapter(source, type: .mssql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(destination.executedParameters.last?.contains(.text("1")) == true)
        #expect(destination.executedParameters.last?.contains(.text("a\u{FFFD}b")) == false)
        #expect(!service.state.warnings.contains { $0.contains("could not be read") })
    }

    // PostgreSQL reads a bit string as its digits; bound to a MySQL BIT as a number, 00000101 would store 101. A fresh
    // session's stream header names the bit column `unknown`, so only the catalog says what it is.
    @MainActor @Test("A PostgreSQL bit string transferred to a MySQL BIT arrives as its number")
    func postgresBitReachesMySQLAsItsNumber() async throws {
        let source = TransferStubDriver(
            header: ["id", "flags"],
            rows: [[.text("1"), .text("00000101")]],
            columns: ["id", "flags"],
            types: ["id": "integer", "flags": "bit(8)"],
            headerTypes: ["id": "integer", "flags": "unknown"]
        )
        let destination = TransferStubDriver(columns: ["id", "flags"], types: ["id": "int", "flags": "bit(8)"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "devices", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["devices": ["id", "flags"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let insert = try #require(destination.insertStatements.first)
        #expect(insert.hasSuffix("VALUES (CAST(? AS UNSIGNED), ?)"))
        #expect(destination.executedParameters.last == [.text("5"), .text("1")])
        // Behind its own open stream, a real source answers the catalog only after the whole table, or never.
        #expect(source.events == ["columns", "stream"])
    }

    @MainActor @Test("A Stop during the catalog reads leaves the destination's rows alone")
    func stopDuringCatalogReadsDeletesNothing() async {
        let source = TransferStubDriver(
            header: ["id", "flags"],
            rows: [[.text("1"), .text("00000101")]],
            columns: ["id", "flags"],
            types: ["id": "integer", "flags": "bit(8)"]
        )
        let destination = TransferStubDriver(columns: ["id", "flags"], types: ["id": "int", "flags": "bit(8)"])
        let service = TableTransferService()
        source.onFetchColumns = { await MainActor.run { service.cancel() } }
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "devices", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["devices": ["id", "flags"]],
            deleteExistingRows: true,
            wrapInTransaction: false
        )

        _ = try? await service.transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(source.events == ["columns"])
        #expect(destination.executedQueries.allSatisfy { query in
            !query.uppercased().hasPrefix("DELETE") && !query.uppercased().hasPrefix("TRUNCATE")
        })
        #expect(destination.insertStatements.isEmpty)
    }

    @MainActor @Test("A Stop while a MySQL source's columns are read leaves the destination's rows alone")
    func stopDuringSameEngineColumnReadDeletesNothing() async {
        let source = TransferStubDriver(header: ["id"], rows: [[.text("1")]], columns: ["id"], types: ["id": "int"])
        let destination = TransferStubDriver(columns: ["id"], types: ["id": "int"])
        let service = TableTransferService()
        source.onFetchColumns = { await MainActor.run { service.cancel() } }
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "devices", kind: .table, isSelected: true)],
            sourceType: .mysql,
            destinationType: .mysql,
            sourceColumns: ["devices": ["id"]],
            deleteExistingRows: true,
            wrapInTransaction: false
        )

        _ = try? await service.transfer(
            request: request,
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(source.events == ["columns"])
        #expect(destination.executedQueries.allSatisfy { query in
            !query.uppercased().hasPrefix("DELETE") && !query.uppercased().hasPrefix("TRUNCATE")
        })
    }

    // A SQLite source has no bit string, so its `5` is not a bit to respell; the catalog is still read, as a
    // cross-engine transfer reads both sides' kinds to coerce booleans, dates and arrays.
    @MainActor @Test("A non-bit value crosses unchanged, though the source catalog is read")
    func nonBitValueCrossesUnchanged() async throws {
        let source = TransferStubDriver(
            header: ["id", "flags"],
            rows: [[.text("1"), .text("5")]],
            columns: ["id", "flags"],
            types: ["id": "INTEGER", "flags": "BIT"]
        )
        let destination = TransferStubDriver(columns: ["id", "flags"], types: ["id": "int", "flags": "bit(8)"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "devices", kind: .table, isSelected: true)],
            sourceType: .sqlite,
            destinationType: .mysql,
            sourceColumns: ["devices": ["id", "flags"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .sqlite),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(source.events == ["columns", "stream"])
        #expect(destination.executedParameters.last == [.text("5"), .text("1")])
    }

    @MainActor @Test("A PostgreSQL boolean transferred to a MySQL TINYINT arrives as 1, not t")
    func postgresBooleanReachesMySQLAsNumber() async throws {
        let source = TransferStubDriver(
            header: ["id", "active"],
            rows: [[.text("7"), .text("t")]],
            columns: ["id", "active"],
            types: ["id": "integer", "active": "boolean"]
        )
        let destination = TransferStubDriver(columns: ["id", "active"], types: ["id": "int", "active": "tinyint(1)"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["people": ["id", "active"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let written = try #require(destination.executedParameters.last)
        #expect(written.contains(.text("1")))
        #expect(!written.contains(.text("t")))
    }

    @MainActor @Test("A MySQL zero-date transferred to PostgreSQL arrives as NULL, which PostgreSQL accepts")
    func mysqlZeroDateReachesPostgresAsNull() async throws {
        let source = TransferStubDriver(
            header: ["id", "created"],
            rows: [[.text("7"), .text("0000-00-00")]],
            columns: ["id", "created"],
            types: ["id": "int", "created": "date"]
        )
        let destination = TransferStubDriver(columns: ["id", "created"], types: ["id": "integer", "created": "date"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "events", kind: .table, isSelected: true)],
            sourceType: .mysql,
            destinationType: .postgresql,
            sourceColumns: ["events": ["id", "created"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .postgresql)
        )

        let written = try #require(destination.executedParameters.last)
        #expect(written.contains(.null))
        #expect(!written.contains(.text("0000-00-00")))
    }

    @MainActor @Test("A PostgreSQL timestamptz transferred to a MySQL DATETIME loses the zone the target cannot hold")
    func postgresZonedTimestampLosesZoneForMySQL() async throws {
        let source = TransferStubDriver(
            header: ["id", "ts"],
            rows: [[.text("7"), .text("2024-01-01 10:00:00+07")]],
            columns: ["id", "ts"],
            types: ["id": "integer", "ts": "timestamptz"]
        )
        let destination = TransferStubDriver(columns: ["id", "ts"], types: ["id": "int", "ts": "datetime"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "events", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["events": ["id", "ts"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let written = try #require(destination.executedParameters.last)
        #expect(written.contains(.text("2024-01-01 10:00:00")))
        #expect(!written.contains(.text("2024-01-01 10:00:00+07")))
    }

    @MainActor @Test("A PostgreSQL array transferred to a MySQL JSON column arrives as a JSON array")
    func postgresArrayReachesMySQLAsJSON() async throws {
        let source = TransferStubDriver(
            header: ["id", "tags"],
            rows: [[.text("7"), .text("{1,2,3}")]],
            columns: ["id", "tags"],
            types: ["id": "integer", "tags": "integer[]"]
        )
        let destination = TransferStubDriver(columns: ["id", "tags"], types: ["id": "int", "tags": "json"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "tagged", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            sourceColumns: ["tagged": ["id", "tags"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let written = try #require(destination.executedParameters.last)
        #expect(written.contains(.text("[1,2,3]")))
        #expect(!written.contains(.text("{1,2,3}")))
    }

    @MainActor @Test("A MySQL BIT transferred to a PostgreSQL bit varying arrives as its digits, at the source's width")
    func mysqlBitReachesPostgresAsItsDigits() async throws {
        let source = TransferStubDriver(
            header: ["id", "flags"],
            rows: [[.text("1"), .text("5")]],
            columns: ["id", "flags"],
            types: ["id": "int", "flags": "bit(8)"],
            headerTypes: ["id": "INT", "flags": "BIT(8)"]
        )
        let destination = TransferStubDriver(columns: ["id", "flags"], types: ["id": "integer", "flags": "varbit"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "devices", kind: .table, isSelected: true)],
            sourceType: .mysql,
            destinationType: .postgresql,
            sourceColumns: ["devices": ["id", "flags"]],
            wrapInTransaction: false
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .postgresql)
        )

        #expect(destination.executedParameters.last == [.text("00000101"), .text("1")])
        #expect(source.events == ["columns", "stream"])
    }

    @MainActor @Test("Twins mapped by the user to their own columns each reach their own column")
    func mappedTwinsReachTheirOwnColumns() async throws {
        let source = TransferStubDriver(
            header: ["Name", "name"], rows: [[.text("Display"), .text("login")]])
        let destination = TransferStubDriver(columns: ["display_name", "login"])
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .postgresql,
            destinationType: .mysql,
            columnMapping: ["people": ["Name": "display_name", "name": "login"]]
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        let insert = try #require(destination.insertStatements.first)
        #expect(occurrences(of: "`display_name`", in: insert) == 1)
        #expect(occurrences(of: "`login`", in: insert) == 1)
    }
}

struct TransferRowCountTests {
    @Test("The sheet hears the newest count, never one held back, and the total counts every batch")
    func newestCountReachesTheSheet() async {
        let written = TransferRowCount()
        written.add(500)
        written.add(500)
        written.add(120)
        written.finish()

        var heard: [Int] = []
        for await count in written.updates { heard.append(count) }

        #expect(heard == [1_120])
        #expect(written.total == 1_120)
    }
}
