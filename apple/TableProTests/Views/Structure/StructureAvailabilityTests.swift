//
//  StructureAvailabilityTests.swift
//  TableProTests
//
//  Which sections and panes the Structure view offers.
//

import Foundation
@testable import TablePro
import Testing

@MainActor
struct StructureAvailabilityTests {
    private static let legacyMySQL = StructureServerSupport(
        unsupportedColumnFields: [],
        unsupportedIndexTypes: [],
        checkConstraintRefusal: "Check constraints need MySQL 8.0.16 or later."
    )

    private static let storageParts = StructureServerSupport(
        unsupportedColumnFields: [], unsupportedIndexTypes: [], offersStorageParts: true
    )

    private let suite: EphemeralDefaults

    init() throws {
        suite = try EphemeralDefaults()
    }

    private func makeEditor(
        _ type: DatabaseType,
        support: StructureServerSupport = .unrestricted
    ) -> StructureDefinitionEditor {
        let editor = StructureDefinitionEditor(
            manager: StructureChangeManager(),
            context: .existingTable(
                connection: TestFixtures.makeConnection(type: type),
                databaseName: "db",
                schemaName: nil,
                tableName: "t",
                objectKind: .table,
                isSessionBound: false
            ),
            defaults: suite.defaults
        )
        editor.serverSupport = support
        return editor
    }

    private func makeSession(_ type: DatabaseType) -> StructureEditingSession {
        StructureEditingSession(
            identity: "db.t",
            connection: TestFixtures.makeConnection(database: "db", type: type),
            databaseName: "db",
            schemaName: nil,
            tableName: "t"
        )
    }

    // MARK: - Sections

    @Test("A MySQL server that discards a CHECK clause is not offered the section")
    func legacyServerHidesConstraints() {
        let editor = makeEditor(.mysql, support: Self.legacyMySQL)
        #expect(!editor.offers(.checkConstraints))
        #expect(editor.sections == [.columns, .indexes, .foreignKeys])
    }

    @Test("A server that keeps them is offered the section, on every engine that has them")
    func modernServerShowsConstraints() {
        #expect(makeEditor(.mysql).offers(.checkConstraints))
        #expect(makeEditor(.postgresql).offers(.checkConstraints))
    }

    @Test("An engine with no check constraints at all leaves the section out either way")
    func engineWithoutChecksStaysHidden() {
        for support in [StructureServerSupport.unrestricted, Self.legacyMySQL] {
            #expect(!makeEditor(.redis, support: support).offers(.checkConstraints))
        }
    }

    @Test("Foreign Keys follows the engine")
    func foreignKeysFollowTheEngine() {
        #expect(makeEditor(.postgresql).offers(.foreignKeys))
        #expect(!makeEditor(.clickhouse).offers(.foreignKeys))
    }

    @Test("Columns and Indexes are listed on every engine, first and in that order")
    func columnsAndIndexesEverywhere() {
        for type in [DatabaseType.mysql, .postgresql, .sqlite, .redis, .clickhouse] {
            let sections = makeEditor(type).sections
            #expect(Array(sections.prefix(2)) == [.columns, .indexes], "\(type.rawValue)")
        }
        #expect(makeEditor(.postgresql).sections == [.columns, .indexes, .foreignKeys, .checkConstraints])
    }

    @Test("A server that withdraws check constraints later takes the section off the page")
    func withdrawingSupportUpdatesTheSections() {
        let editor = makeEditor(.mysql)
        #expect(editor.sections.contains(.checkConstraints))

        editor.serverSupport = Self.legacyMySQL

        #expect(!editor.sections.contains(.checkConstraints))
    }

    // MARK: - Column order

    @Test("A server that refuses a column reorder withholds the drag and the commands, with the driver's reason")
    func serverReorderRefusalWithholdsTheDrag() {
        let refusal = "This server's release cannot change the column order."
        let editor = makeEditor(.mysql, support: StructureServerSupport(
            unsupportedColumnFields: [], unsupportedIndexTypes: [], columnReorderRefusal: refusal
        ))
        let adapter = editor.adapter(for: .columns)

        #expect(adapter.columnReorderAvailability == .unavailable(reason: refusal))
        #expect(!adapter.model.configuration.rowReorder.isEnabled)
        #expect(adapter.model.configuration.rowReorder.unavailableReason == refusal)
        #expect(!adapter.model.configuration.commands.contains(.moveRows))

        editor.serverSupport = .unrestricted

        #expect(adapter.columnReorderAvailability.isAvailable)
        #expect(adapter.model.configuration.rowReorder.isEnabled)
    }

    // MARK: - Panes

    @Test("Columns and DDL are offered on every engine, Columns first")
    func columnsAndDDLEverywhere() {
        for type in [DatabaseType.mysql, .postgresql, .redis, .clickhouse] {
            let panes = makeSession(type).availablePanes
            #expect(panes.first == .columns, "\(type.rawValue)")
            #expect(panes.contains(.ddl), "\(type.rawValue)")
        }
    }

    @Test("Each section the engine offers is its own item, and a withdrawn one is not")
    func sectionsAreItems() {
        let session = makeSession(.mysql)
        #expect(session.availablePanes.contains(.checkConstraints))

        session.serverSupport = Self.legacyMySQL

        #expect(!session.availablePanes.contains(.checkConstraints))
        #expect(session.availablePanes.contains(.foreignKeys))
    }

    @Test("Triggers follows the engine")
    func triggersFollowTheEngine() {
        #expect(makeSession(.mysql).availablePanes.contains(.triggers))
        #expect(makeSession(.postgresql).availablePanes.contains(.triggers))
        #expect(!makeSession(.redis).availablePanes.contains(.triggers))
    }

    @Test("Parts follows the driver's storage parts, whatever the engine")
    func partsFollowsTheDriver() {
        let session = makeSession(.clickhouse)
        #expect(!session.availablePanes.contains(.parts))

        session.serverSupport = Self.storageParts
        #expect(session.availablePanes.contains(.parts))

        session.pane = .parts
        session.serverSupport = Self.legacyMySQL
        #expect(!session.availablePanes.contains(.parts))
        #expect(session.pane == .columns)
    }

    @Test("Panes keep one order: the sections, then Triggers, DDL, Parts")
    func panesKeepTheirOrder() {
        let mysql = makeSession(.mysql)
        #expect(mysql.availablePanes == mysql.editor.sections.map(StructurePane.init) + [.triggers, .ddl])
        let clickhouse = makeSession(.clickhouse)
        clickhouse.serverSupport = Self.storageParts
        #expect(clickhouse.availablePanes == clickhouse.editor.sections.map(StructurePane.init) + [.ddl, .parts])
    }

    @Test("Turning owner and privileges off makes a read DDL stale and leaves an unread one alone")
    func accessToggleMarksTheReadDDLStale() {
        var state = StructureLoadState()
        state.markStale(.ddl)
        #expect(state.needsFetch(.ddl))
        state.markFetched(.ddl)
        #expect(!state.needsFetch(.ddl))
        state.markStale(.ddl)
        #expect(state.needsFetch(.ddl))
        #expect(state.hasData(.ddl))
    }

    @Test("A driver that reads table privileges adds Privileges between Triggers and DDL")
    func privilegesFollowTriggers() {
        let postgres = makeSession(.postgresql)
        #expect(!postgres.availablePanes.contains(.privileges))
        postgres.serverSupport = StructureServerSupport(
            unsupportedColumnFields: [], unsupportedIndexTypes: [], offersTableAccess: true
        )
        #expect(postgres.availablePanes == postgres.editor.sections.map(StructurePane.init) + [.triggers, .privileges, .ddl])
    }
}
