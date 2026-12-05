//
//  TabSessionRegistryTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct TabSessionRegistryTests {
    @Test("session(for:) returns nil for an unregistered id")
    func sessionForUnregisteredIdIsNil() {
        let registry = TabSessionRegistry()
        #expect(registry.session(for: UUID()) == nil)
    }

    @Test("register stores the session by id")
    func registerStoresSession() {
        let registry = TabSessionRegistry()
        let session = TabSession()

        registry.register(session)

        #expect(registry.session(for: session.id) === session)
    }

    @Test("register replaces an existing session for the same id")
    func registerReplacesExisting() {
        let registry = TabSessionRegistry()
        let id = UUID()
        let first = TabSession(id: id)
        let second = TabSession(id: id)

        registry.register(first)
        registry.register(second)

        #expect(registry.session(for: id) === second)
    }

    @Test("unregister removes the entry")
    func unregisterRemovesEntry() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)

        registry.unregister(id: session.id)

        #expect(registry.session(for: session.id) == nil)
    }

    @Test("removeAll clears every registered session")
    func removeAllClearsAll() {
        let registry = TabSessionRegistry()
        let first = TabSession()
        let second = TabSession()
        registry.register(first)
        registry.register(second)

        registry.removeAll()

        #expect(registry.session(for: first.id) == nil)
        #expect(registry.session(for: second.id) == nil)
    }

    @Test("Multiple sessions coexist under distinct ids")
    func multipleSessionsCoexist() {
        let registry = TabSessionRegistry()
        let first = TabSession()
        let second = TabSession()

        registry.register(first)
        registry.register(second)

        #expect(registry.session(for: first.id) === first)
        #expect(registry.session(for: second.id) === second)
    }

    // MARK: - dataRevision

    private func makeRows(_ names: [String]) -> TableRows {
        let rows = ContiguousArray(
            names.enumerated().map { index, name in
                Row(id: .existing(index), values: [.text(name)])
            }
        )
        return TableRows(rows: rows, columns: ["name"], columnTypes: [.text(rawType: nil)])
    }

    @Test("setTableRows bumps dataRevision so a same-size result still counts as a change")
    func setTableRowsBumpsDataRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)

        registry.setTableRows(makeRows(["a", "b"]), for: session.id)
        let afterFirst = session.dataRevision
        registry.setTableRows(makeRows(["c", "d"]), for: session.id)

        #expect(afterFirst > 0)
        #expect(session.dataRevision > afterFirst)
    }

    @Test("Committing a store-backed result seals its store so the off-screen budget can spill it")
    func committedStoreBackedResultIsSealed() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        let rows = TableRows.from(
            queryRows: [[.text("1"), .text("a")], [.text("2"), .text("b")]],
            columns: ["id", "name"],
            columnTypes: [.integer(rawType: nil), .text(rawType: nil)]
        )
        #expect(rows.store?.isFinished == false)

        registry.setTableRows(rows, for: session.id)

        #expect(registry.tableRows(for: session.id).store?.isFinished == true)
    }

    @Test("updateTableRows bumps dataRevision")
    func updateTableRowsBumpsDataRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows(["a"]), for: session.id)
        let before = session.dataRevision

        registry.updateTableRows(for: session.id) { rows in
            rows.appendPage([[.text("b")]], startingAt: 1)
        }

        #expect(session.dataRevision > before)
    }

    // A buffer allocated while the old one is still held cannot share its address, so a copy always moves it.
    @Test("An edit writes into the session's buffer instead of copying every row")
    func editWritesInPlace() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows((0..<1_000).map { "r\($0)" }), for: session.id)

        for row in [0, 499, 999] {
            let before = Self.bufferAddress(registry.tableRows(for: session.id))
            registry.updateTableRows(for: session.id) { rows in
                rows.edit(row: row, column: 0, value: .text("edited"))
            }
            #expect(Self.bufferAddress(registry.tableRows(for: session.id)) == before)
        }

        let rows = registry.tableRows(for: session.id)
        #expect(rows.rows.count == 1_000)
        #expect(rows.value(at: 499, column: 0) == .text("edited"))
        #expect(rows.value(at: 500, column: 0) == .text("r500"))
    }

    private static func bufferAddress(_ rows: TableRows) -> UInt {
        rows.rows.withUnsafeBufferPointer { UInt(bitPattern: $0.baseAddress) }
    }

    // MARK: - rowSetRevision

    @Test("A cell edit moves dataRevision and leaves rowSetRevision alone")
    func cellEditKeepsRowSetRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows(["a", "b"]), for: session.id)
        let dataBefore = session.dataRevision
        let rowSetBefore = session.rowSetRevision

        let delta = registry.updateTableRows(for: session.id) { rows in
            rows.edit(row: 1, column: 0, value: .text("z"))
        }

        #expect(delta == .cellChanged(row: 1, column: 0))
        #expect(session.dataRevision > dataBefore)
        #expect(session.rowSetRevision == rowSetBefore)
    }

    @Test("Inserting, removing or replacing rows moves rowSetRevision")
    func structuralMutationsMoveRowSetRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows(["a", "b"]), for: session.id)

        let beforeInsert = session.rowSetRevision
        registry.updateTableRows(for: session.id) { rows in
            rows.appendInsertedRow(values: [.text("c")])
        }
        #expect(session.rowSetRevision > beforeInsert)

        let beforeRemove = session.rowSetRevision
        registry.updateTableRows(for: session.id) { rows in
            rows.remove(at: IndexSet(integer: 0))
        }
        #expect(session.rowSetRevision > beforeRemove)

        let beforeReplace = session.rowSetRevision
        registry.updateTableRows(for: session.id) { rows in
            rows.replace(rows: [[.text("x")]])
        }
        #expect(session.rowSetRevision > beforeReplace)
    }

    @Test("Metadata that keeps every row, and a mutation that changes nothing, leave rowSetRevision alone")
    func nonStructuralMutationsKeepRowSetRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows(["a"]), for: session.id)
        let before = session.rowSetRevision

        registry.updateTableRows(for: session.id) { rows in
            rows.updateDisplayMetadata(columnComments: ["name": "the name"])
        }
        registry.updateTableRows(for: session.id) { rows in
            rows.remove(at: IndexSet(integer: 9))
        }

        #expect(session.rowSetRevision == before)
    }

    @Test("Replacing and removing the buffer each move rowSetRevision")
    func bufferReplacementMovesRowSetRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)

        registry.setTableRows(makeRows(["a"]), for: session.id)
        let afterSet = session.rowSetRevision
        registry.setTableRows(makeRows(["b"]), for: session.id)
        let afterSecondSet = session.rowSetRevision
        registry.removeTableRows(for: session.id)

        #expect(afterSet > 0)
        #expect(afterSecondSet > afterSet)
        #expect(session.rowSetRevision > afterSecondSet)
    }

    @Test("removeTableRows bumps dataRevision")
    func removeTableRowsBumpsDataRevision() {
        let registry = TabSessionRegistry()
        let session = TabSession()
        registry.register(session)
        registry.setTableRows(makeRows(["a"]), for: session.id)
        let before = session.dataRevision

        registry.removeTableRows(for: session.id)

        #expect(session.dataRevision > before)
    }

    // MARK: - Stale mark

    private static func rowsChange(at instant: ContinuousClock.Instant = .now) -> TableFreshness.Change {
        TableFreshness.Change(extent: .rows, at: instant)
    }

    @Test("Marking a tab stale keeps its rows")
    func markingStaleKeepsTheRows() {
        let registry = TabSessionRegistry()
        let stale = UUID()
        registry.setTableRows(makeRows(["a", "b", "c"]), for: stale)

        registry.recordChange(Self.rowsChange(), for: stale)

        #expect(registry.isStale(stale))
        #expect(registry.tableRows(for: stale).rows.count == 3)
    }

    @Test("A tab whose last result was empty can be marked stale")
    func emptyResultCanBeMarkedStale() {
        let registry = TabSessionRegistry()
        let tabId = UUID()
        registry.setTableRows(makeRows([]), for: tabId)

        registry.recordChange(Self.rowsChange(), for: tabId)

        #expect(registry.isStale(tabId))
    }

    @Test("Only a fetched result clears the stale mark, not rows the tab already held nor late metadata")
    func onlyAFetchedResultClearsTheStaleMark() {
        let registry = TabSessionRegistry()
        let tabId = UUID()
        registry.setTableRows(makeRows(["a"]), for: tabId)
        let changedAt = ContinuousClock.now
        registry.recordChange(Self.rowsChange(at: changedAt), for: tabId)

        registry.setTableRows(makeRows(["a"]), for: tabId)
        registry.updateTableRows(for: tabId) { _ in .none }
        #expect(registry.isStale(tabId))

        registry.recordRead(
            TableFreshness.Read(startedAt: changedAt.advanced(by: .milliseconds(1)), includesDefinition: false),
            for: tabId
        )
        #expect(!registry.isStale(tabId))
    }

    @Test("A result whose query claimed the tab before the change keeps the tab stale when it commits")
    func aReadThatStartedBeforeTheChangeKeepsTheMark() {
        let registry = TabSessionRegistry()
        let tabId = UUID()
        let claimedAt = ContinuousClock.now
        registry.setTableRows(makeRows(["a"]), for: tabId)
        registry.recordChange(Self.rowsChange(at: claimedAt.advanced(by: .milliseconds(5))), for: tabId)

        registry.recordRead(TableFreshness.Read(startedAt: claimedAt, includesDefinition: false), for: tabId)

        #expect(registry.isStale(tabId))
    }

    @Test("A definition change asks the next load to fetch the definition until one that did commits")
    func aDefinitionChangeNeedsARead() {
        let registry = TabSessionRegistry()
        let tabId = UUID()
        let changedAt = ContinuousClock.now
        registry.setTableRows(makeRows(["a"]), for: tabId)
        registry.recordChange(TableFreshness.Change(extent: .definition, at: changedAt), for: tabId)
        #expect(registry.needsDefinition(tabId))

        let later = changedAt.advanced(by: .milliseconds(1))
        registry.recordRead(TableFreshness.Read(startedAt: later, includesDefinition: false), for: tabId)
        #expect(registry.needsDefinition(tabId))
        #expect(registry.isStale(tabId))

        registry.recordRead(TableFreshness.Read(startedAt: later, includesDefinition: true), for: tabId)
        #expect(!registry.needsDefinition(tabId))
        #expect(!registry.isStale(tabId))
    }
}
