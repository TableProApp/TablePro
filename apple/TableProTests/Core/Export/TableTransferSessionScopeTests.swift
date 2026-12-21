//
//  TableTransferSessionScopeTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

private struct InsertFailure: Error {}
private struct ColumnReadFailure: Error {}

private final class ScopedTransferDriver: PluginDriverStub, @unchecked Sendable {
    private let lock = NSLock()
    private var log: [String] = []
    private var isInTransaction = false
    private let header: [String]
    private let rows: [PluginRow]
    private let opensScope: Bool
    private let failsInserts: Bool
    private let alwaysGenerated: String?
    private let onInsert: (@Sendable () async -> Void)?
    // From the first OFF on, the server is gone: every OFF fails and the state cannot be read.
    private let losesConnectionAtOff: Bool
    private var isConnectionLost = false
    // The server refuses every OFF and stays connected.
    private let refusesOff: Bool
    // Reads of the columns that succeed before every later one fails.
    private let columnReadsThatSucceed: Int?
    private var columnReads = 0

    init(
        header: [String] = [],
        rows: [PluginRow] = [],
        opensScope: Bool = true,
        failsInserts: Bool = false,
        alwaysGenerated: String? = nil,
        onInsert: (@Sendable () async -> Void)? = nil,
        inUserTransaction: Bool = false,
        losesConnectionAtOff: Bool = false,
        refusesOff: Bool = false,
        columnReadsThatSucceed: Int? = nil
    ) {
        self.isInTransaction = inUserTransaction
        self.losesConnectionAtOff = losesConnectionAtOff
        self.refusesOff = refusesOff
        self.columnReadsThatSucceed = columnReadsThatSucceed
        self.header = header
        self.rows = rows
        self.opensScope = opensScope
        self.failsInserts = failsInserts
        self.alwaysGenerated = alwaysGenerated
        self.onInsert = onInsert
    }

    var events: [String] { lock.withLock { log } }

    var supportsTransactions: Bool { true }

    private func record(_ event: String) {
        lock.withLock { log.append(event) }
    }

    func openSessionScope(for purpose: PluginSessionPurpose) async throws -> PluginSessionScope? {
        record("open \(purpose)")
        guard opensScope else { return nil }
        return PluginSessionScope(
            purpose: purpose, saved: [], applied: [PluginSessionSetting(name: "time_zone", value: "+00:00")])
    }

    func closeSessionScope(_ scope: PluginSessionScope) async throws {
        record("close \(scope.purpose)")
    }

    func sessionTransactionState() async -> PluginSessionTransactionState {
        let (isOpen, isLost) = lock.withLock { (isInTransaction, isConnectionLost) }
        if isLost { return .unknown }
        return isOpen ? .inTransaction : .idle
    }

    func disconnect() { record("disconnect") }

    func beginTransaction() async throws { recordTransaction("begin", isOpen: true) }
    func commitTransaction() async throws { recordTransaction("commit", isOpen: false) }
    func rollbackTransaction() async throws { recordTransaction("rollback", isOpen: false) }

    private func recordTransaction(_ event: String, isOpen: Bool) {
        lock.withLock {
            log.append(event)
            isInTransaction = isOpen
        }
    }

    func defaultExportQuery(table: String, schema: String?) -> String? {
        "SELECT * FROM \(table)"
    }

    func streamRows(query: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        record("stream")
        let streamHeader = PluginStreamHeader(columns: header, columnTypeNames: header.map { _ in "TEXT" })
        let batch = rows
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(streamHeader))
            continuation.yield(.rows(batch))
            continuation.finish()
        }
    }

    func fetchColumns(table: String, schema: String?) async throws -> [PluginColumnInfo] {
        let read = lock.withLock {
            columnReads += 1
            return columnReads
        }
        if let columnReadsThatSucceed, read > columnReadsThatSucceed { throw ColumnReadFailure() }
        return alwaysGenerated.map { [PluginColumnInfo(name: $0, dataType: "int", identityKind: .always)] } ?? []
    }

    func execute(query: String) async throws -> PluginQueryResult {
        if query.hasPrefix("SET IDENTITY_INSERT") { record(query) }
        if query.hasPrefix("DELETE") { record("delete") }
        if refusesOff, query.hasSuffix(" OFF") { throw InsertFailure() }
        if losesConnectionAtOff, query.hasSuffix(" OFF") {
            lock.withLock { isConnectionLost = true }
            throw InsertFailure()
        }
        return .empty
    }

    func executeParameterized(query: String, parameters: [PluginCellValue]) async throws -> PluginQueryResult {
        record("insert")
        await onInsert?()
        if failsInserts { throw InsertFailure() }
        return PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }
}

@MainActor
struct TableTransferSessionScopeTests {
    private func adapter(_ driver: ScopedTransferDriver, type: DatabaseType) -> PluginDriverAdapter {
        PluginDriverAdapter(connection: DatabaseConnection(name: "Test", type: type), pluginDriver: driver)
    }

    private func makeSource() -> ScopedTransferDriver {
        ScopedTransferDriver(
            header: ["id", "born"],
            rows: [[.text("0"), .text("0000-00-00")], [.text("1"), .text("2020-00-15")]]
        )
    }

    private func makeRequest(
        from sourceType: DatabaseType,
        to destinationType: DatabaseType,
        petsScope: PluginExportRowScope = .unrestricted
    ) -> TableTransferService.Request {
        TableTransferService.Request(
            objects: [
                ExportObjectItem(name: "people", kind: .table, isSelected: true),
                ExportObjectItem(name: "pets", kind: .table, isSelected: true, rowScope: petsScope)
            ],
            sourceType: sourceType,
            destinationType: destinationType,
            columnMapping: [
                "people": ["id": "id", "born": "born"],
                "pets": ["id": "id", "born": "born"]
            ]
        )
    }

    /// Once around every table, so the destination's scope outlives each table's own transaction.
    @Test("A same-engine transfer reads under the source's scope and writes under the destination's")
    func sameEngineTransferPinsBothSessions() async throws {
        let source = makeSource()
        let destination = ScopedTransferDriver()
        let service = TableTransferService()

        try await service.transfer(
            request: makeRequest(from: .mysql, to: .mysql),
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(service.state.transferredRows == 4)
        #expect(source.events == ["open verbatimRead", "stream", "stream", "close verbatimRead"])
        #expect(destination.events == [
            "open verbatimWrite",
            "begin", "insert", "commit",
            "begin", "insert", "commit",
            "close verbatimWrite"
        ])
    }

    @Test("A failed transfer still closes both scopes")
    func failedTransferClosesBothScopes() async {
        let source = makeSource()
        let destination = ScopedTransferDriver(failsInserts: true)

        await #expect(throws: TableTransferError.self) {
            try await TableTransferService().transfer(
                request: makeRequest(from: .mysql, to: .mysql),
                sourceDriver: adapter(source, type: .mysql),
                destinationDriver: adapter(destination, type: .mysql)
            )
        }

        #expect(source.events.first == "open verbatimRead")
        #expect(source.events.last == "close verbatimRead")
        #expect(destination.events.first == "open verbatimWrite")
        #expect(destination.events.last == "close verbatimWrite")
        #expect(destination.events.contains("rollback"))
    }

    @Test("A stopped transfer still closes both scopes")
    func stoppedTransferClosesBothScopes() async {
        let service = TableTransferService()
        let source = makeSource()
        let destination = ScopedTransferDriver(onInsert: { await service.cancel() })

        // A Stop stays a cancellation, so the sheet reports it as stopped rather than as a failed transfer.
        await #expect(throws: PluginImportCancellationError.self) {
            try await service.transfer(
                request: makeRequest(from: .mysql, to: .mysql),
                sourceDriver: adapter(source, type: .mysql),
                destinationDriver: adapter(destination, type: .mysql)
            )
        }

        #expect(source.events == ["open verbatimRead", "stream", "close verbatimRead"])
        #expect(destination.events == ["open verbatimWrite", "begin", "insert", "rollback", "close verbatimWrite"])
    }

    @Test("A transfer between engines opens no scope")
    func crossEngineTransferOpensNoScope() async throws {
        let source = makeSource()
        let destination = ScopedTransferDriver()

        try await TableTransferService().transfer(
            request: makeRequest(from: .postgresql, to: .mysql),
            sourceDriver: adapter(source, type: .postgresql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(!source.events.contains { $0.hasPrefix("open") })
        #expect(!destination.events.contains { $0.hasPrefix("open") })
        #expect(destination.events.filter { $0 == "insert" }.count == 2)
    }

    private static func identityInsert(_ table: String, _ value: String) -> String {
        "SET IDENTITY_INSERT \"\(table)\" \(value)"
    }

    @Test("Each table's rows run inside its own IDENTITY_INSERT", arguments: [DatabaseType.mssql, .dameng])
    func identityColumnsTakeTheSourceValues(destinationType: DatabaseType) async throws {
        let destination = ScopedTransferDriver(alwaysGenerated: "id")

        try await TableTransferService().transfer(
            request: makeRequest(from: .mysql, to: destinationType),
            sourceDriver: adapter(makeSource(), type: .mysql),
            destinationDriver: adapter(destination, type: destinationType)
        )

        #expect(destination.events == [
            "begin", Self.identityInsert("people", "ON"), "insert", "commit", Self.identityInsert("people", "OFF"),
            "begin", Self.identityInsert("pets", "ON"), "insert", "commit", Self.identityInsert("pets", "OFF")
        ])
    }

    // The session cannot answer once the connection is gone, and that is no sign the rows are safe.
    @Test("Rows that joined the user's transaction are not reported kept when the session closes on a failed OFF")
    func lostConnectionAtOffReportsTheJoinedRows() async throws {
        let destination = ScopedTransferDriver(alwaysGenerated: "id", inUserTransaction: true, losesConnectionAtOff: true)
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .mysql,
            destinationType: .mssql,
            columnMapping: ["people": ["id": "id", "born": "born"]],
            deleteExistingRows: false
        )
        let destinationDriver = adapter(destination, type: .mssql)
        try await destinationDriver.connect()

        let error = await #expect(throws: IdentityInsertSessionClosedError.self) {
            try await TableTransferService().transfer(
                request: request,
                sourceDriver: adapter(makeSource(), type: .mysql),
                destinationDriver: destinationDriver
            )
        }

        #expect(error?.loss == .unconfirmed)
        #expect(!destination.events.contains("commit"))
        #expect(destination.events.last == "disconnect")
    }

    private func unwrappedEmptyingRequest(
        from sourceType: DatabaseType, to destinationType: DatabaseType
    ) -> TableTransferService.Request {
        TableTransferService.Request(
            objects: [
                ExportObjectItem(name: "people", kind: .table, isSelected: true),
                ExportObjectItem(name: "pets", kind: .table, isSelected: true)
            ],
            sourceType: sourceType,
            destinationType: destinationType,
            columnMapping: [
                "people": ["id": "id", "born": "born"],
                "pets": ["id": "id", "born": "born"]
            ],
            deleteExistingRows: true,
            wrapInTransaction: false
        )
    }

    @Test("A twice-refused OFF stops the transfer and closes the session before the next table is emptied")
    func refusedOffStopsBeforeTheNextTable() async throws {
        let destination = ScopedTransferDriver(alwaysGenerated: "id", refusesOff: true)
        let destinationDriver = adapter(destination, type: .mssql)
        try await destinationDriver.connect()

        await #expect(throws: InsertFailure.self) {
            try await TableTransferService().transfer(
                request: unwrappedEmptyingRequest(from: .mysql, to: .mssql),
                sourceDriver: adapter(makeSource(), type: .mysql),
                destinationDriver: destinationDriver
            )
        }

        let off = Self.identityInsert("people", "OFF")
        #expect(destination.events == [
            "delete", Self.identityInsert("people", "ON"), "insert", off, off, off, "disconnect"
        ])
    }

    @Test("A transfer between engines takes the identity columns from the read it already made")
    func identityComesFromTheFirstColumnRead() async throws {
        let destination = ScopedTransferDriver(alwaysGenerated: "id", columnReadsThatSucceed: 1)
        let request = TableTransferService.Request(
            objects: [ExportObjectItem(name: "people", kind: .table, isSelected: true)],
            sourceType: .mysql,
            destinationType: .mssql,
            columnMapping: ["people": ["id": "id", "born": "born"]]
        )

        try await TableTransferService().transfer(
            request: request,
            sourceDriver: adapter(makeSource(), type: .mysql),
            destinationDriver: adapter(destination, type: .mssql)
        )

        #expect(destination.events == [
            "begin", Self.identityInsert("people", "ON"), "insert", "commit", Self.identityInsert("people", "OFF")
        ])
    }

    @Test("A destination whose identity columns cannot be read stops the transfer before anything is deleted")
    func unreadIdentityStopsBeforeTheDelete() async {
        let destination = ScopedTransferDriver(alwaysGenerated: "id", columnReadsThatSucceed: 0)

        // One engine on both sides, so nothing read the destination's columns before the sink.
        await #expect(throws: ColumnReadFailure.self) {
            try await TableTransferService().transfer(
                request: unwrappedEmptyingRequest(from: .mssql, to: .mssql),
                sourceDriver: adapter(makeSource(), type: .mssql),
                destinationDriver: adapter(destination, type: .mssql)
            )
        }

        #expect(!destination.events.contains("delete"))
        #expect(!destination.events.contains("insert"))
    }

    @Test("A column the transfer leaves out opens no IDENTITY_INSERT")
    func unwrittenIdentityColumnOpensNothing() async throws {
        let destination = ScopedTransferDriver(alwaysGenerated: "row_no")

        try await TableTransferService().transfer(
            request: makeRequest(from: .mysql, to: .mssql),
            sourceDriver: adapter(makeSource(), type: .mysql),
            destinationDriver: adapter(destination, type: .mssql)
        )

        #expect(destination.events == ["begin", "insert", "commit", "begin", "insert", "commit"])
    }

    @Test("A failed transfer turns IDENTITY_INSERT off")
    func failedTransferTurnsIdentityInsertOff() async {
        let destination = ScopedTransferDriver(failsInserts: true, alwaysGenerated: "id")

        await #expect(throws: TableTransferError.self) {
            try await TableTransferService().transfer(
                request: makeRequest(from: .mysql, to: .mssql),
                sourceDriver: adapter(makeSource(), type: .mysql),
                destinationDriver: adapter(destination, type: .mssql)
            )
        }

        #expect(destination.events == [
            "begin", Self.identityInsert("people", "ON"), "insert", "rollback", Self.identityInsert("people", "OFF")
        ])
    }

    @Test("A stopped transfer turns IDENTITY_INSERT off")
    func stoppedTransferTurnsIdentityInsertOff() async {
        let service = TableTransferService()
        let destination = ScopedTransferDriver(alwaysGenerated: "id", onInsert: { await service.cancel() })

        await #expect(throws: PluginImportCancellationError.self) {
            try await service.transfer(
                request: makeRequest(from: .mysql, to: .mssql),
                sourceDriver: adapter(makeSource(), type: .mysql),
                destinationDriver: adapter(destination, type: .mssql)
            )
        }

        #expect(destination.events.last == Self.identityInsert("people", "OFF"))
    }

    /// One filtered table is enough: the scopes span every table of the transfer.
    @Test("A transfer with a row filter reads and writes on the sessions as they are")
    func filteredTransferOpensNoScope() async throws {
        let source = makeSource()
        let destination = ScopedTransferDriver()
        let service = TableTransferService()

        try await service.transfer(
            request: makeRequest(
                from: .mysql, to: .mysql, petsScope: PluginExportRowScope(filter: "born > NOW() - INTERVAL 1 DAY")
            ),
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(service.state.transferredRows == 4)
        #expect(!source.events.contains { $0.hasPrefix("open") })
        #expect(!destination.events.contains { $0.hasPrefix("open") })
    }

    @Test("A transfer limited to some rows keeps the scopes")
    func limitedTransferKeepsScopes() async throws {
        let source = makeSource()
        let destination = ScopedTransferDriver()

        try await TableTransferService().transfer(
            request: makeRequest(from: .mysql, to: .mysql, petsScope: PluginExportRowScope(rowLimit: 1)),
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(source.events.first == "open verbatimRead")
        #expect(source.events.last == "close verbatimRead")
        #expect(destination.events.first == "open verbatimWrite")
        #expect(destination.events.last == "close verbatimWrite")
    }

    @Test("A destination with no scope closes the source's and still transfers every row")
    func destinationWithoutScopeStillTransfers() async throws {
        let source = makeSource()
        let destination = ScopedTransferDriver(opensScope: false)
        let service = TableTransferService()

        try await service.transfer(
            request: makeRequest(from: .mysql, to: .mysql),
            sourceDriver: adapter(source, type: .mysql),
            destinationDriver: adapter(destination, type: .mysql)
        )

        #expect(service.state.transferredRows == 4)
        #expect(source.events == ["open verbatimRead", "close verbatimRead", "stream", "stream"])
        #expect(destination.events.first == "open verbatimWrite")
        #expect(!destination.events.contains("close verbatimWrite"))
    }
}
