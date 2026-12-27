import Foundation
@testable import TablePro
import TableProFFI
import TableProPluginKit
import Testing

struct OracleEngineDetailsTests {
    // MARK: - Lists

    @Test("A listed table carries its comment and partition count, and its schema when several are listed")
    func tables() {
        let table = EngineTableSummary(
            schema: "HR", name: "SALES", kind: .partitionedTable, comment: "by year", partitions: 4
        )
        let one = OracleEngineDriver.tableInfo(table, namesSchema: false)
        #expect(one?.type == "PARTITIONED TABLE")
        #expect(one?.comment == "by year")
        #expect(one?.partitionCount == 4)
        #expect(one?.schema == nil)
        #expect(OracleEngineDriver.tableInfo(table, namesSchema: true)?.schema == "HR")
    }

    @Test("A schema says how many tables it has, and its size only where the login may know")
    func schemas() {
        let sized = OracleEngineDriver.databaseMetadata(EngineSchemaSummary(name: "HR", tables: 7, bytes: 65_536))
        let unsized = OracleEngineDriver.databaseMetadata(EngineSchemaSummary(name: "HR", tables: 7, bytes: nil))
        #expect(sized.tableCount == 7)
        #expect(sized.sizeBytes == 65_536)
        #expect(unsized.sizeBytes == nil)
    }

    @Test("Two tables whose names Swift can't tell apart stop a whole-schema read")
    func collidingNames() throws {
        let read = try OracleEngineDriver.byTable([(name: "A", values: [1, 2]), (name: "B", values: [3])])
        #expect(read == ["A": [1, 2], "B": [3]])
        #expect(throws: PluginCatalogNameCollision.self) {
            try OracleEngineDriver.byTable([(name: "CAF\u{C9}", values: [1]), (name: "CAFE\u{301}", values: [2])])
        }
    }

    @Test("A routine that doesn't compile is listed as invalid")
    func routines() {
        let routine = OracleEngineDriver.routineInfo(
            EngineRoutineSummary(schema: "HR", name: "TAX", isFunction: true, valid: false)
        )
        #expect(routine.kind == .function)
        #expect(routine.identity == "FUNCTION")
        #expect(routine.attributes == [PluginObjectAttribute(label: "Status", value: "INVALID")])
    }

    // MARK: - Triggers

    private func trigger(
        _ timing: EngineTriggerTiming,
        on target: EngineTriggerTarget = .relation(table: TableName(schema: "HR", name: "EMP")),
        forEachRow: Bool = false,
        condition: String? = nil
    ) -> PluginTriggerInfo {
        OracleEngineDriver.triggerInfo(EngineTriggerSummary(
            schema: "HR", name: "T", target: target, timing: timing, forEachRow: forEachRow,
            events: "INSERT OR UPDATE", enabled: false, condition: condition, definition: "CREATE TRIGGER T"
        ))
    }

    @Test("A trigger says when it fires, for what, and whether it is on")
    func triggers() {
        let row = trigger(.before, forEachRow: true, condition: "NEW.ID > 0")
        #expect(row.timing == "BEFORE")
        #expect(row.orientation == "ROW")
        #expect(row.event == "INSERT OR UPDATE")
        #expect(row.table == "EMP")
        #expect(row.enabled == false)
        #expect(row.definition == "CREATE TRIGGER T")
        #expect(row.attributes == [PluginObjectAttribute(label: "When", value: "NEW.ID > 0")])
        #expect(trigger(.after).orientation == "STATEMENT")
        #expect(trigger(.insteadOf).timing == "INSTEAD OF")
    }

    @Test("A compound trigger fires at more than one level, and one on a schema has no table")
    func otherTriggers() {
        #expect(trigger(.compound).timing == "COMPOUND")
        #expect(trigger(.compound).orientation == nil)
        #expect(trigger(.after, on: .schema).table == nil)
    }

    // MARK: - Partitions

    @Test("A partition with parts of its own says so, and each part names it")
    func partitions() {
        let partitions = OracleEngineDriver.partitions([
            EnginePartition(name: "Y25", position: 1, rows: 10, parent: nil),
            EnginePartition(name: "Y25_A", position: 1, rows: nil, parent: "Y25"),
            EnginePartition(name: "Y26", position: 2, rows: nil, parent: nil),
        ])
        #expect(partitions.map(\.isSubpartitioned) == [true, false, false])
        #expect(partitions.map(\.parentPartitionName) == [nil, "Y25", nil])
        #expect(partitions.map(\.ordinalPosition) == [1, 1, 2])
        #expect(partitions.map(\.rowCount) == [10, nil, nil])
        #expect(partitions.allSatisfy { $0.relationType == nil })
    }

    // MARK: - Changes

    @Test("A drop names no schema where the object is in the current one", arguments: [
        (String?.none, String?.none), ("", nil), ("HR", nil), ("SALES", "SALES"),
    ])
    func dropTargets(schema: String?, expected: String?) {
        let target = OracleEngineDriver.dropTarget("EMP", schema: schema, currentSchema: "HR")
        #expect(target == TableName(schema: expected, name: "EMP"))
    }

    @Test("A comment goes on what the list calls the object", arguments: [
        ("TABLE", EngineRelationKind?.some(.table)), ("PARTITIONED TABLE", .table), ("view", .view),
        ("MATERIALIZED VIEW", .materializedView), ("SEQUENCE", nil),
    ])
    func commentedKinds(type: String, expected: EngineRelationKind?) {
        #expect(OracleEngineStructure.relationKind(type) == expected)
    }

    @Test("A reorder carries what undoes it, is no plan where nothing moves, and says why it can't be done")
    func columnReorder() throws {
        func reorder(_ statements: [String], refusal: SaveBlockerTag? = nil) -> EngineColumnReorder {
            EngineColumnReorder(plan: EnginePlan(statements: statements, refusal: refusal), undo: ["UNDO"])
        }
        let plan = try #require(try OracleEngineStructure.reorderPlan(reorder(["HIDE", "SHOW"]), table: "T"))
        #expect(plan.statements == ["HIDE", "SHOW"])
        #expect(plan.compensation == ["UNDO"])
        #expect(plan.cost == .metadataOnly)
        #expect(try OracleEngineStructure.reorderPlan(reorder([]), table: "T") == nil)
        #expect(throws: OracleEngineError.self) {
            try OracleEngineStructure.reorderPlan(reorder([], refusal: .noTableSource), table: "T")
        }
    }

    // MARK: - Session

    @Test("A password about to expire is the only thing a login warns of")
    func loginWarnings() {
        #expect(OracleEngineDriver.warning(for: []) == nil)
        #expect(OracleEngineDriver.warning(for: [.tlsNotUsed]) == nil)
        #expect(OracleEngineDriver.warning(for: [.passwordExpires(days: 6)])?.contains("6") == true)
        #expect(OracleEngineDriver.warning(for: [.tlsNotUsed, .passwordExpires(days: nil)])?.contains("has expired") == true)
    }

    @Test("Rows the startup commands left are not lost with the session, and rows after them are")
    func heldRows() {
        let mine = TableName(schema: "HR", name: "MINE")
        let startup = TableName(schema: "HR", name: "STARTUP")
        var held = OracleHeldRows()

        held.answer([startup], at: .now)
        held.startupCommandsFinished()
        #expect(held.state.isEmpty)
        held.answer([startup, mine], at: .now)
        #expect(held.state == .temporaryTableRows)
        held.answer([startup], at: .now)
        #expect(held.state.isEmpty)
    }

    @Test("Rows added to a table the startup commands filled are lost with the session")
    func heldRowsAddedLater() {
        let startup = TableName(schema: "HR", name: "STARTUP")
        var held = OracleHeldRows()
        held.note(.writesRows)
        held.answer([startup], at: .now)
        held.startupCommandsFinished()

        held.note([])
        held.answer([startup], at: .now)
        #expect(held.state.isEmpty)
        held.note(.writesRows)
        held.answer([startup], at: .now)
        #expect(held.state == .temporaryTableRows)
        held.answer([], at: .now)
        #expect(held.state.isEmpty)
    }

    @Test("Each startup command and statement of the person's is asked about, and a file's only now and then")
    func heldRowsPace() {
        let now = ContinuousClock.now
        var held = OracleHeldRows()
        held.answer([], at: now)
        #expect(held.isWorthAsking(afterPersonsStatement: false, at: now))
        held.startupCommandsFinished()
        #expect(held.isWorthAsking(afterPersonsStatement: true, at: now))
        #expect(!held.isWorthAsking(afterPersonsStatement: false, at: now + .milliseconds(100)))
        #expect(held.isWorthAsking(afterPersonsStatement: false, at: now + .seconds(2)))
    }

    @Test("Another way through the tunnel is asked for by address, and none is a refusal")
    func forwards() async {
        struct Closed: Error {}
        let opened = await OracleEngineForwarder.localPort(to: "node2", port: 1_522) { host, port in
            #expect(host == "node2")
            #expect(port == 1_522)
            return PluginForwardedEndpoint(host: "127.0.0.1", port: 50_001)
        }
        let refused = await OracleEngineForwarder.localPort(to: "node2", port: 1_522) { _, _ in throw Closed() }
        #expect(opened == 50_001)
        #expect(refused == nil)
    }
}
