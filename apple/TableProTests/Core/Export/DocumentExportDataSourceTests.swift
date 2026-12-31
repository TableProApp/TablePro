import Foundation
import TableProPluginKit
import Testing
@testable import TablePro

private final class DocumentRowsSource: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId = "MongoDB"
    let elements: [PluginExportStreamElement]

    init(_ elements: [PluginExportStreamElement]) { self.elements = elements }

    func streamExportRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        streamExportRows(table: object.name, databaseName: object.databaseName)
    }

    func streamExportRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        AsyncThrowingStream { continuation in
            for element in elements { continuation.yield(element) }
            continuation.finish()
        }
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        PluginExportStreamElement.cells(streamExportRows(table: table, databaseName: databaseName))
    }

    func execute(query: String) async throws -> PluginQueryResult { .empty }
    func fetchTableDDL(table: String, databaseName: String) async throws -> String { "" }
    func quoteIdentifier(_ identifier: String) -> String { identifier }
    func escapeStringLiteral(_ value: String) -> String { value }
    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
}

private final class DocumentExportDriver: PluginDriverStub, @unchecked Sendable {
    let document: PluginExportDocument
    private let lock = NSLock()
    private var captured: [(String, Bool)] = []

    init(document: PluginExportDocument) { self.document = document }

    var calls: [(String, Bool)] { lock.withLock { captured } }

    func defaultExportQuery(table: String, schema: String?) -> String? { "db.records.find({})" }

    func streamExportRows(query: String, context: PluginStatementContext) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        lock.withLock { captured.append((query, context.readOnly)) }
        return AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["value"], columnTypeNames: ["VARCHAR"])))
            continuation.yield(.rows([[.text("42")]], documents: [document]))
            continuation.finish()
        }
    }

    func execute(query: String) async throws -> PluginQueryResult {
        var result = PluginQueryResult(
            columns: ["value"], columnTypeNames: ["VARCHAR"], rows: [[.text("42")]],
            rowsAffected: 0, executionTime: 0
        )
        result.exportDocuments = [document]
        return result
    }
}

// A document read again from its stored bytes, counting how often its fields are built.
private final class CountedFields: PluginExportFieldSource, @unchecked Sendable {
    private let stored: [PluginExportField]
    private let lock = NSLock()
    private var built = 0

    init(_ stored: [PluginExportField]) { self.stored = stored }

    var builds: Int { lock.withLock { built } }
    var fieldNames: [String] { stored.map(\.name) }

    func makeFields() -> [PluginExportField] {
        lock.withLock { built += 1 }
        return stored
    }

    static func == (lhs: CountedFields, rhs: CountedFields) -> Bool { lhs === rhs }
}

@MainActor
struct DocumentExportDataSourceTests {
    private func field(_ name: String, _ json: String, type: String = "VARCHAR", cell: PluginCellValue) -> PluginExportField {
        PluginExportField(name: name, canonicalJSON: json, typeName: type, cellValue: cell)
    }

    private func collect(_ source: any PluginExportDataSource) async throws -> [PluginExportDocument]? {
        var documents: [PluginExportDocument] = []
        let object = PluginExportTable(name: "records", databaseName: "", tableType: "table")
        for try await element in source.streamExportRows(for: object) {
            if case .rows(_, let batch) = element {
                guard let batch else { return nil }
                documents += batch
            }
        }
        return documents
    }

    @Test func tableAndQueryAdaptersKeepDriverDocuments() async throws {
        let document = PluginExportDocument(fields: [field("value", #"{"$numberInt":"42"}"#, type: "INTEGER", cell: .text("42"))])
        let plugin = DocumentExportDriver(document: document)
        let driver = PluginDriverAdapter(connection: TestFixtures.makeConnection(type: .mongodb), pluginDriver: plugin)
        let table = ExportDataSourceAdapter(driver: driver, databaseType: .mongodb)
        #expect(try await collect(table) == [document])
        #expect(plugin.calls.first?.1 == true)
        let query = StreamingQueryExportDataSource(query: "db.records.find({})", driver: driver, databaseType: .mongodb)
        #expect(try await collect(query) == [document])
        let result = try await driver.execute(query: "db.records.find({})")
        #expect(result.exportDocuments == [document])
    }

    @Test func columnMasksCoverMinorityTypesAndLateFields() async throws {
        let document = PluginExportDocument(fields: [
            field("value", #"{"$numberInt":"42"}"#, type: "INTEGER", cell: .text("42")),
            field("late", #""private""#, cell: .text("private")),
            field("kept", #"{"$numberLong":"7"}"#, type: "BIGINT", cell: .text("7"))
        ])
        let base = DocumentRowsSource([
            .header(PluginStreamHeader(columns: ["value"], columnTypeNames: ["VARCHAR"])),
            .rows([[.text("42")]], documents: [document])
        ])
        let policy = MaskingPolicy(rules: [
            MaskingRule(pattern: "VARCHAR", target: .type),
            MaskingRule(pattern: "late", style: .null)
        ])
        let source = MaskingExportDataSource.wrapping(base, policy: policy)
        let result = try #require(try await collect(source)?.first)
        #expect(result.fields[0].canonicalJSON == #""••••""#)
        #expect(result.fields[1].canonicalJSON == #""••••""#)
        #expect(result.fields[2] == document.fields[2])
    }

    @Test func queryRulesUseUnknownTableAndFirstMatch() async throws {
        let document = PluginExportDocument(fields: [field("email", #""jane@example.com""#, cell: .text("jane@example.com"))])
        let base = DocumentRowsSource([
            .header(PluginStreamHeader(columns: [], columnTypeNames: [])),
            .rows([[]], documents: [document])
        ])
        let policy = MaskingPolicy(rules: [
            MaskingRule(pattern: "users.email", style: .null),
            MaskingRule(pattern: "*", style: .lastFour)
        ])
        let source = MaskingExportDataSource.wrapping(base, policy: policy, source: .result(maskedAs: [nil]))
        let documents = try await collect(source)
        #expect(documents?.first?.fields.first?.canonicalJSON == "null")
    }

    @Test func documentRowsNeedHeaderAndMatchingCount() async {
        let batches: [[PluginExportStreamElement]] = [
            [.rows([[]], documents: [])],
            [.header(PluginStreamHeader(columns: [], columnTypeNames: [])), .rows([[]], documents: [])]
        ]
        for elements in batches {
            let source = MaskingExportDataSource.wrapping(
                DocumentRowsSource(elements), policy: MaskingPolicy(rules: [MaskingRule(pattern: "*")])
            )
            await #expect(throws: (any Error).self) { _ = try await collect(source) }
        }
    }

    @Test func selectionKeepsDocumentIdentityAcrossReorderAndPages() async throws {
        let first = PluginExportDocument(fields: [field("value", #""first""#, cell: .text("first"))])
        let second = PluginExportDocument(fields: [field("value", #"{"$numberInt":"2"}"#, type: "INTEGER", cell: .text("2"))])
        var rows = TableRows.from(
            queryRows: [[.text("first")]], columns: ["value"], columnTypes: [.text(rawType: "VARCHAR")],
            exportDocuments: [first]
        )
        rows.appendPage([[.text("2")]], startingAt: 1, exportDocuments: [second])
        rows.reorderRows(ContiguousArray(rows.rows.reversed()))
        let source = QueryResultExportDataSource(detachedRows: rows, rowIndices: [0], databaseTypeId: "MongoDB")
        #expect(try await collect(source) == [second])
        rows.remove(rowIDs: [.existing(0)])
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == [second])
    }

    @Test func gridMaskChangeRedactsSnapshotAndBaseline() async throws {
        let document = PluginExportDocument(fields: [field("value", #""secret""#, cell: .text("secret"))])
        var rows = TableRows.from(
            queryRows: [[.text("secret")]], columns: ["value"], columnTypes: [.text(rawType: "VARCHAR")],
            exportDocuments: [document]
        )
        rows.addMasks(ColumnMasks(styles: [0: .null]))
        let source = QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")
        let documents = try await collect(source)
        #expect(documents?.first?.fields.first?.canonicalJSON == "null")
        #expect(rows.exportDocument(of: rows.rows[0].id)?.document.canonicalJSON.contains("secret") == false)
    }

    @Test func documentMaskingPreservesOrGrowsTheSizeBound() {
        let fields = [field("value", #""secret""#, cell: .text("secret"))]
        let original = PluginExportDocument(fields: fields, bsonSizeUpperBound: 23)
        let unchanged = ExportDocumentMasking.document(original, columns: ["value"], masks: .none)
        #expect(unchanged == original)

        let masked = ExportDocumentMasking.document(original, columns: ["value"], masks: ColumnMasks(styles: [0: .full]))
        #expect(masked.bsonSizeUpperBound == 23 + MaskedValue.bullets.utf8.count + 5)
        let nulled = ExportDocumentMasking.document(original, columns: ["value"], masks: ColumnMasks(styles: [0: .null]))
        #expect(nulled.bsonSizeUpperBound == original.bsonSizeUpperBound)

        let bounds: [Int?] = [nil, Int.max]
        for bound in bounds {
            let unbounded = PluginExportDocument(fields: fields, bsonSizeUpperBound: bound)
            let result = ExportDocumentMasking.document(unbounded, columns: ["value"], masks: ColumnMasks(styles: [0: .full]))
            #expect(result.bsonSizeUpperBound == nil)
        }
    }

    @Test func documentColumnMasksUseGridCellsAndDoNotMaskTwice() async throws {
        let document = PluginExportDocument(fields: [
            field("value", #"{"$binary":{"base64":"YWJjZA==","subType":"04"}}"#, type: "UUID", cell: .text("UUID(abcd)"))
        ])
        for style in [MaskingStyle.lastFour, .hash] {
            var rows = TableRows.from(
                queryRows: [[.bytes(Data("abcd".utf8))]], columns: ["value"], columnTypes: [.text(rawType: "BLOB")],
                exportDocuments: [document], masks: ColumnMasks(styles: [0: style])
            )
            let first = try #require(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB"))?.first)
            #expect(first.fields[0].cellValue == rows.value(at: 0, column: 0))
            rows.addMasks(ColumnMasks(styles: [0: .full]), policy: MaskingPolicy(rules: [MaskingRule(pattern: "*")]))
            let again = try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB"))
            #expect(again == [first])
        }
    }

    @Test func gridPolicyMasksActualTypeAndSurvivesReplacement() async throws {
        let document = PluginExportDocument(fields: [
            field("value", #"{"$numberInt":"42"}"#, type: "INTEGER", cell: .text("42"))
        ])
        let policy = MaskingPolicy(rules: [MaskingRule(pattern: "INTEGER", target: .type)])
        var rows = TableRows.from(
            queryRows: [[.text("42")]], columns: ["value"], columnTypes: [.text(rawType: "VARCHAR")],
            exportDocuments: [document], exportPolicy: policy
        )
        rows.replace(rows: [[.text("42")]], exportDocuments: [document])
        let documents = try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB"))
        #expect(documents?.first?.fields.first?.canonicalJSON == #""••••""#)
    }

    @Test("With nothing to mask a document is kept as read, and a mask added later still reaches it")
    func unmaskedDocumentKeptAsRead() async throws {
        let document = PluginExportDocument(
            fields: [field("value", #""secret""#, cell: .text("secret"))], bsonSizeUpperBound: 40
        )
        var rows = TableRows.from(
            queryRows: [[.text("secret")]], columns: ["value"], columnTypes: [.text(rawType: "VARCHAR")],
            exportDocuments: [document]
        )
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == [document])

        rows.addMasks(ColumnMasks(styles: [0: .full]), policy: .none)
        let masked = try #require(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")))
        #expect(masked.count == 1)
        #expect(masked.first?.fields.first?.cellValue != .text("secret"))
    }

    @Test("A policy alone masks a document's field at read, as before")
    func policyMasksAtRead() async throws {
        let document = PluginExportDocument(fields: [field("email", #""a@b.c""#, cell: .text("a@b.c"))])
        let rows = TableRows.from(
            queryRows: [[.text("a@b.c")]], columns: ["email"], columnTypes: [.text(rawType: "VARCHAR")],
            exportDocuments: [document], exportPolicy: MaskingPolicy(rules: [MaskingRule(pattern: "email")])
        )
        let masked = try #require(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")))
        #expect(masked.first?.fields.first?.cellValue != .text("a@b.c"))
    }

    @Test func editsAndAbsentChangesRequireSavedDocumentsButUndoRestoresThem() async throws {
        let document = PluginExportDocument(fields: [field("value", "null", cell: .null)])
        var rows = TableRows.from(
            queryRows: [[.null]], columns: ["value"], columnTypes: [.text(rawType: "VARCHAR")], exportDocuments: [document]
        )
        rows.edit(row: 0, column: 0, value: .text("new"))
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == nil)
        rows.edit(row: 0, column: 0, value: .null)
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == [document])
        rows.edit(row: 0, column: 0, value: .null, isAbsent: true)
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == nil)
        rows.edit(row: 0, column: 0, value: .null)
        rows.appendInsertedRow(values: [.text("new")])
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == nil)
    }

    private static let mixedFields = [
        PluginExportField(name: "email", canonicalJSON: #""a@b.c""#, typeName: "VARCHAR", cellValue: .text("a@b.c")),
        PluginExportField(name: "value", canonicalJSON: #"{"$numberInt":"42"}"#, typeName: "INTEGER", cellValue: .text("42")),
        PluginExportField(name: "late", canonicalJSON: #""kept""#, typeName: "VARCHAR", cellValue: .text("kept"))
    ]

    private static func page(
        _ document: PluginExportDocument, masks: ColumnMasks = .none, policy: MaskingPolicy = .none
    ) -> TableRows {
        TableRows.from(
            queryRows: [[.text("a@b.c"), .text("42")]], columns: ["email", "value"],
            columnTypes: [.text(rawType: "VARCHAR"), .text(rawType: "VARCHAR")],
            exportDocuments: [document], masks: masks, exportPolicy: policy
        )
    }

    @Test("Browsing, masking and editing a page build no document, and an export builds each one once")
    func onlyAnExportBuildsDocuments() async throws {
        let source = CountedFields(Self.mixedFields)
        var rows = Self.page(PluginExportDocument(source: source, bsonSizeUpperBound: 60))
        _ = rows.record(withID: .existing(0)) == rows.record(withID: .existing(0))
        rows.edit(row: 0, column: 1, value: .text("43"))
        #expect(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB")) == nil)
        rows.edit(row: 0, column: 1, value: .text("42"))
        #expect(source.builds == 0)

        let document = try #require(try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB"))?.first)
        #expect(source.builds == 0)
        #expect(document.fields == Self.mixedFields)
        #expect(source.builds == 1)

        rows.addMasks(ColumnMasks(styles: [0: .full]), policy: MaskingPolicy(rules: [MaskingRule(pattern: "late")]))
        #expect(source.builds == 1)
        _ = try await collect(QueryResultExportDataSource(detachedRows: rows, databaseTypeId: "MongoDB"))
        #expect(source.builds == 2)
    }

    @Test("A document built on demand is masked exactly as one built at the read")
    func deferredDocumentsTakeTheSameMasks() async throws {
        let eager = PluginExportDocument(fields: Self.mixedFields, bsonSizeUpperBound: 60)
        let deferred = PluginExportDocument(source: CountedFields(Self.mixedFields), bsonSizeUpperBound: 60)
        let policy = MaskingPolicy(rules: [
            MaskingRule(pattern: "email", style: .email), MaskingRule(pattern: "INTEGER", target: .type)
        ])
        let stricter = MaskingPolicy(rules: [MaskingRule(pattern: "*", style: .null)])
        let masks = policy.columnMasks(table: nil, columns: ["email", "value"], typeNames: ["VARCHAR", "VARCHAR"])

        var exports: [[PluginExportDocument]?] = []
        for document in [eager, deferred] {
            var loadedMasked = Self.page(document, masks: masks, policy: policy)
            exports.append(try await collect(QueryResultExportDataSource(detachedRows: loadedMasked, databaseTypeId: "MongoDB")))
            loadedMasked.addMasks(ColumnMasks(styles: [0: .null, 1: .null]), policy: stricter)
            exports.append(try await collect(QueryResultExportDataSource(detachedRows: loadedMasked, databaseTypeId: "MongoDB")))
            var maskedLater = Self.page(document)
            maskedLater.addMasks(masks, policy: policy)
            exports.append(try await collect(QueryResultExportDataSource(detachedRows: maskedLater, databaseTypeId: "MongoDB")))
        }
        #expect(Array(exports[0..<3]) == Array(exports[3..<6]))
        for export in exports {
            let fields = try #require(export?.first?.fields)
            #expect(fields.map(\.name) == ["email", "value", "late"])
            #expect(fields[0].cellValue != .text("a@b.c"))
            #expect(fields[1].cellValue != .text("42"))
        }
        // A field an earlier rule masked keeps that mask; one it left alone takes the new rule.
        #expect(exports[1]?.first?.fields[0] == exports[0]?.first?.fields[0])
        #expect(exports[1]?.first?.fields[2].canonicalJSON == "null")
    }

    @Test("Rows masked for a reader outside the app carry no document the stricter mask missed")
    func externallyMaskedRowsHoldNoDocument() {
        let rows = Self.page(PluginExportDocument(fields: Self.mixedFields))
        #expect(rows.exportDocument(of: .existing(0)) != nil)
        #expect(rows.externallyMasked(by: ColumnMasks(styles: [0: .null])).exportDocument(of: .existing(0)) == nil)
    }
}
