import Foundation
import TableProPluginKit
import Testing

// A PostgreSQL schema with table inheritance. Children are named and listed ahead of their parents, so only the
// inheritance read puts a parent first.
private final class InheritingCatalog: PluginExportDataSource, @unchecked Sendable {
    let databaseTypeId = "PostgreSQL"
    let inheritance: [String: PluginTableInheritance]
    var foreignKeys: [String: [PluginForeignKeyInfo]] = [:]
    var failsInheritanceRead = false
    private let lock = NSLock()
    private var recorded: [String] = []

    init(_ inheritance: [String: PluginTableInheritance]) {
        self.inheritance = inheritance
    }

    var reads: [String] {
        lock.withLock { recorded }
    }

    private func record(_ read: String) {
        lock.withLock { recorded.append(read) }
    }

    func streamRows(table: String, databaseName: String) -> AsyncThrowingStream<PluginStreamElement, Error> {
        record("rows \(table)")
        return Self.oneRow()
    }

    func streamRows(for object: PluginExportTable) -> AsyncThrowingStream<PluginStreamElement, Error> {
        record("rows \(object.name)")
        return Self.oneRow()
    }

    func streamRows(
        for object: PluginExportTable,
        excludingDescendants descendants: [PluginExportTable]?
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let excluded = descendants.map { $0.map(\.name).joined(separator: ",") } ?? "all"
        record("rows \(object.name) without \(excluded)")
        return Self.oneRow()
    }

    private static func oneRow() -> AsyncThrowingStream<PluginStreamElement, Error> {
        AsyncThrowingStream { continuation in
            continuation.yield(.header(PluginStreamHeader(columns: ["id"], columnTypeNames: ["integer"])))
            continuation.yield(.rows([[.text("1")]]))
            continuation.finish()
        }
    }

    func fetchAllTableInheritance(databaseName: String) async throws -> [String: PluginTableInheritance] {
        record("inheritance \(databaseName)")
        if failsInheritanceRead { throw CocoaError(.fileReadNoPermission) }
        return inheritance
    }

    func fetchForeignKeys(table: String, databaseName: String) async throws -> [PluginForeignKeyInfo] {
        foreignKeys[table] ?? []
    }

    var tableDDLIncludesForeignKeys: Bool { false }

    func fetchTableDDL(table: String, databaseName: String) async throws -> String {
        let parents = inheritance[table]?.parents ?? []
        let inherits = parents.isEmpty
            ? "" : " INHERITS (\(parents.map { "\($0.schema ?? "").\($0.name)" }.joined(separator: ", ")))"
        return "CREATE TABLE \(databaseName).\(table) (id integer)\(inherits)"
    }

    func execute(query: String) async throws -> PluginQueryResult {
        PluginQueryResult(columns: [], columnTypeNames: [], rows: [], rowsAffected: 0, executionTime: 0)
    }

    func quoteIdentifier(_ identifier: String) -> String { "\"\(identifier)\"" }
    func escapeStringLiteral(_ value: String) -> String { value }
    func fetchApproximateRowCount(table: String, databaseName: String) async throws -> Int? { nil }
}

private func node(_ name: String) -> ForeignKeyTopologicalSort.Table {
    ForeignKeyTopologicalSort.Table(name: name, schema: "app")
}

private func table(
    _ name: String, in schema: String = "app", structure: Bool = true, rows: Bool = true
) -> PluginExportTable {
    PluginExportTable(
        name: name, databaseName: schema, tableType: "table", optionValues: [structure, false, rows], schema: schema,
        kind: .table
    )
}

private func line(startingWith prefix: String, in text: String) -> Int? {
    text.components(separatedBy: "\n").firstIndex { $0.hasPrefix(prefix) }
}

// parent <- b_middle <- a_leaf, each listed and named ahead of its parent.
private let chain: [String: PluginTableInheritance] = [
    "parent": PluginTableInheritance(descendants: [node("a_leaf"), node("b_middle")]),
    "b_middle": PluginTableInheritance(parents: [node("parent")], descendants: [node("a_leaf")]),
    "a_leaf": PluginTableInheritance(parents: [node("b_middle")])
]

struct SQLExportInheritanceTests {
    @Test("An inheritance child is created after its parents, whatever order the tables were listed in")
    func childFollowsParent() async throws {
        let source = InheritingCatalog(chain)
        let output = try await SQLExportHarness.shared.dump(
            tables: [table("a_leaf"), table("b_middle"), table("parent")], dataSource: source
        )
        let parent = try #require(line(startingWith: "CREATE TABLE app.parent", in: output.text))
        let middle = try #require(line(startingWith: "CREATE TABLE app.b_middle", in: output.text))
        let leaf = try #require(line(startingWith: "CREATE TABLE app.a_leaf", in: output.text))
        #expect(parent < middle && middle < leaf)
        #expect(source.reads.filter { $0.hasPrefix("inheritance") } == ["inheritance app"])
    }

    @Test("A table whose every descendant is exported with rows gives only its own; theirs come with them")
    func everyDescendantExported() async throws {
        let source = InheritingCatalog(chain)
        _ = try await SQLExportHarness.shared.dump(
            tables: [table("a_leaf"), table("b_middle"), table("parent")], dataSource: source
        )
        #expect(Set(source.reads.filter { $0.hasPrefix("rows") })
            == ["rows parent without all", "rows b_middle without all", "rows a_leaf"])
    }

    @Test("A table whose middle descendant is not exported leaves out only the rows the dump writes elsewhere")
    func skippedMiddleKeepsItsRows() async throws {
        let source = InheritingCatalog(chain)
        _ = try await SQLExportHarness.shared.dump(tables: [table("a_leaf"), table("parent")], dataSource: source)
        #expect(Set(source.reads.filter { $0.hasPrefix("rows") }) == ["rows parent without a_leaf", "rows a_leaf"])
    }

    @Test("A descendant below a written table is left out of the ancestor's read, since that table's read returns it")
    func descendantBelowAWrittenTable() async throws {
        let source = InheritingCatalog(chain)
        _ = try await SQLExportHarness.shared.dump(tables: [table("b_middle"), table("parent")], dataSource: source)
        #expect(Set(source.reads.filter { $0.hasPrefix("rows") }) == ["rows parent without all", "rows b_middle"])
    }

    @Test("Rows loaded into existing tables keep the foreign key order, which no CREATE overrides")
    func dataOnlyKeepsForeignKeyOrder() async throws {
        let source = InheritingCatalog([
            "z_parent": PluginTableInheritance(descendants: [node("a_child")]),
            "a_child": PluginTableInheritance(parents: [node("z_parent")])
        ])
        source.foreignKeys = ["z_parent": [PluginForeignKeyInfo(
            name: "p_fk", column: "child_id", referencedTable: "a_child", referencedColumn: "id", referencedSchema: "app"
        )]]
        let output = try await SQLExportHarness.shared.dump(
            tables: [table("z_parent", structure: false), table("a_child", structure: false)], dataSource: source
        )
        let child = try #require(line(startingWith: "INSERT INTO \"app\".\"a_child\"", in: output.text))
        let parent = try #require(line(startingWith: "INSERT INTO \"app\".\"z_parent\"", in: output.text))
        #expect(child < parent)
    }

    // p <- a, p <- b, and leaf under both a and b: a read of either returns leaf's rows.
    @Test("A descendant under two written tables is written by one of them only")
    func sharedDescendantIsWrittenOnce() async throws {
        let source = InheritingCatalog([
            "p": PluginTableInheritance(descendants: [node("a"), node("b"), node("leaf")]),
            "a": PluginTableInheritance(parents: [node("p")], descendants: [node("leaf")]),
            "b": PluginTableInheritance(parents: [node("p")], descendants: [node("leaf")]),
            "leaf": PluginTableInheritance(parents: [node("a"), node("b")])
        ])
        _ = try await SQLExportHarness.shared.dump(tables: [table("p"), table("a"), table("b")], dataSource: source)
        #expect(Set(source.reads.filter { $0.hasPrefix("rows") }) == ["rows p without all", "rows a", "rows b without all"])
    }

    @Test("A descendant exported without its rows keeps them in its ancestor's, so none are lost")
    func structureOnlyChildKeepsItsRowsInTheParent() async throws {
        let source = InheritingCatalog(chain)
        _ = try await SQLExportHarness.shared.dump(
            tables: [table("a_leaf", rows: false), table("b_middle", rows: false), table("parent")], dataSource: source
        )
        #expect(source.reads.filter { $0.hasPrefix("rows") } == ["rows parent"])
    }

    @Test("A parent exported alone keeps its children's rows, which the dump has nowhere else")
    func parentAloneReadsEveryRow() async throws {
        let source = InheritingCatalog(chain)
        _ = try await SQLExportHarness.shared.dump(tables: [table("parent")], dataSource: source)
        #expect(source.reads.filter { $0.hasPrefix("rows") } == ["rows parent"])
    }

    // A foreign key from the parent to its child makes a cycle, which keeps listed order; the CREATE still needs the parent.
    @Test("A foreign key cycle between a parent and its child still creates the parent first")
    func foreignKeyCycleKeepsTheParentFirst() async throws {
        let source = InheritingCatalog([
            "parent": PluginTableInheritance(descendants: [node("a_child")]),
            "a_child": PluginTableInheritance(parents: [node("parent")])
        ])
        source.foreignKeys = [
            "parent": [PluginForeignKeyInfo(
                name: "p_fk", column: "id", referencedTable: "a_child", referencedColumn: "id", referencedSchema: "app"
            )],
            "a_child": [PluginForeignKeyInfo(
                name: "c_fk", column: "id", referencedTable: "parent", referencedColumn: "id", referencedSchema: "app"
            )]
        ]
        let output = try await SQLExportHarness.shared.dump(tables: [table("a_child"), table("parent")], dataSource: source)

        let parent = try #require(line(startingWith: "CREATE TABLE app.parent", in: output.text))
        let child = try #require(line(startingWith: "CREATE TABLE app.a_child", in: output.text))
        #expect(parent < child)
    }

    @Test("Two schemas whose names differ only in Unicode form each read their own inheritance")
    func unicodeTwinSchemasReadApart() async throws {
        let source = InheritingCatalog([:])
        _ = try await SQLExportHarness.shared.dump(
            tables: [table("t", in: "caf\u{E9}"), table("t", in: "cafe\u{301}")], dataSource: source
        )
        let reads = source.reads.filter { $0.hasPrefix("inheritance") }.map { Array($0.utf8) }
        #expect(reads == [Array("inheritance caf\u{E9}".utf8), Array("inheritance cafe\u{301}".utf8)])
    }

    @Test("A table whose name differs from a parent's only in Unicode form does not take its descendants")
    func unicodeTwinTableKeepsItsOwnRows() async throws {
        let source = InheritingCatalog([
            "caf\u{E9}": PluginTableInheritance(descendants: [node("kid")]),
            "kid": PluginTableInheritance(parents: [node("caf\u{E9}")])
        ])
        _ = try await SQLExportHarness.shared.dump(
            tables: [table("cafe\u{301}"), table("caf\u{E9}")], dataSource: source
        )
        let reads = source.reads.filter { $0.hasPrefix("rows") }.map { Array($0.utf8) }
        #expect(reads.contains(Array("rows cafe\u{301}".utf8)))
        #expect(reads.contains(Array("rows caf\u{E9}".utf8)))
        #expect(!reads.contains { String(decoding: $0, as: UTF8.self).contains("without") })
    }

    @Test("An inheritance read that fails is named in the warnings and the export goes on")
    func failedInheritanceReadWarns() async throws {
        let source = InheritingCatalog([:])
        source.failsInheritanceRead = true
        let output = try await SQLExportHarness.shared.dump(tables: [table("parent")], dataSource: source)
        #expect(output.result.warnings.contains { $0.contains("inherit") })
        #expect(output.text.contains("CREATE TABLE app.parent"))
    }
}
