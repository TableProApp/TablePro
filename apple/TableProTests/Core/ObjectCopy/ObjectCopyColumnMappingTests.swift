//
//  ObjectCopyColumnMappingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct ObjectCopyColumnMappingTests {
    private static let sourceColumns = [
        PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true),
        PluginColumnInfo(name: "full_name", dataType: "varchar(80)"),
        PluginColumnInfo(name: "email", dataType: "varchar(120)")
    ]

    private static let targetColumns = [
        PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true),
        PluginColumnInfo(name: "name", dataType: "varchar(80)"),
        PluginColumnInfo(name: "email", dataType: "varchar(120)")
    ]

    private static let selection = ObjectCopySelection(kind: .table, name: "people", schema: nil)

    private static func endpoint(_ database: String) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: database, schema: nil),
            connectionName: database,
            databaseType: .mysql,
            safeModeLevel: .silent,
            color: .blue
        )
    }

    private static func read(_ columns: [PluginColumnInfo]) -> TableStructureRead {
        TableStructureRead(
            table: PluginTableInfo(name: "people", type: "TABLE", schema: nil, comment: nil),
            columns: columns,
            indexes: [],
            foreignKeys: [],
            metadata: nil,
            failure: nil
        )
    }

    private static func draft(
        policy: ObjectCopyExistingPolicy,
        content: ObjectCopyContent = .data,
        mapping: [String: String]? = nil,
        emptiesExistingTables: Bool = false,
        targetColumns: [PluginColumnInfo] = targetColumns
    ) throws -> ObjectCopyTableDraft {
        let source = read(sourceColumns)
        let target = read(targetColumns)
        return ObjectCopyTableDraft(
            selection: selection,
            read: source,
            snapshot: try #require(source.snapshot),
            targetSnapshot: try #require(target.snapshot),
            existsInTarget: true,
            sourceSchema: nil,
            targetSchema: nil,
            targetServerVersion: nil,
            request: request(
                policy: policy, content: content, mapping: mapping, emptiesExistingTables: emptiesExistingTables
            )
        )
    }

    private static func request(
        policy: ObjectCopyExistingPolicy,
        content: ObjectCopyContent = .data,
        mapping: [String: String]? = nil,
        emptiesExistingTables: Bool = false
    ) -> ObjectCopyRequest {
        ObjectCopyRequest(
            source: endpoint("shop"),
            destination: .existing(endpoint("archive")),
            objects: [selection],
            content: content,
            existingPolicy: policy,
            columnMappings: mapping.map { [selection.id: $0] } ?? [:],
            emptiesExistingTables: emptiesExistingTables
        )
    }

    @Test("A generated column is left out by its exact name, not with an ordinary one that differs in case or Unicode form",
          arguments: [("Total", "total"), ("e\u{301}", "\u{E9}")])
    func generatedColumnsAreMatchedExactly(ordinary: String, generated: String) throws {
        let columns = [
            PluginColumnInfo(name: "id", dataType: "int", isNullable: false, isPrimaryKey: true),
            PluginColumnInfo(name: ordinary, dataType: "int"),
            PluginColumnInfo(name: generated, dataType: "int", isGenerated: true),
        ]
        let pairs = ObjectCopyTableDraft.writableColumnPairs(
            columns: columns, snapshot: try #require(Self.read(columns).snapshot), targetSnapshot: nil
        )
        #expect(pairs.map { Array($0.source.utf8) } == [Array("id".utf8), Array(ordinary.utf8)])
    }

    @Test("Adding rows to a table pairs its columns by name and offers every column on both sides")
    func appendOffersTheColumns() throws {
        let draft = try Self.draft(policy: .appendData)

        #expect(draft.sourceColumns == ["id", "email"])
        #expect(draft.targetColumns == ["id", "email"])
        let choices = try #require(draft.columnChoices)
        #expect(choices.sourceColumns == ["id", "full_name", "email"])
        #expect(choices.targetColumns == ["id", "name", "email"])
        #expect(!choices.isMappedByHand)
    }

    @Test("A column paired by hand is read under the source's name and written under the target's")
    func handMappingPairsDifferentNames() throws {
        let draft = try Self.draft(
            policy: .appendData,
            mapping: ["id": "id", "full_name": "name"]
        )

        #expect(draft.sourceColumns == ["id", "full_name"])
        #expect(draft.targetColumns == ["id", "name"])
        #expect(draft.copiesData)
        #expect(draft.columnChoices?.isMappedByHand == true)
    }

    @Test("A pairing that names a column the target lacks, or one column twice, writes neither the second nor the missing")
    func staleOrDoubledPairsAreDropped() throws {
        let draft = try Self.draft(
            policy: .appendData,
            mapping: ["id": "id", "full_name": "email", "email": "email", "legacy": "nickname"]
        )

        #expect(draft.sourceColumns == ["id", "full_name"])
        #expect(draft.targetColumns == ["id", "email"])
    }

    @Test("Delete existing rows first empties a table the copy adds rows to, and only when asked")
    func deleteFirstEmptiesOnAppend() throws {
        #expect(try Self.draft(policy: .appendData, emptiesExistingTables: true).emptiesFirst)
        #expect(try !Self.draft(policy: .appendData).emptiesFirst)
        #expect(try !Self.draft(policy: .appendData, content: .structure, emptiesExistingTables: true).emptiesFirst)
    }

    @Test("A table the copy replaces is written from the source's own columns, so nothing is paired by hand")
    func replaceOffersNoPairing() throws {
        let draft = try Self.draft(policy: .replace, content: .structureAndData, mapping: ["full_name": "name"])

        #expect(draft.columnChoices == nil)
        #expect(draft.targetColumns == ["id", "full_name", "email"])
    }

    @Test("A table that shares no column with the target keeps the review open with every column to pair")
    func noSharedColumnAwaitsPairing() throws {
        let draft = try Self.draft(
            policy: .appendData,
            targetColumns: [PluginColumnInfo(name: "customer_ref", dataType: "int")]
        )

        #expect(!draft.copiesData)
        let choices = try #require(draft.columnChoices)
        #expect(choices.sourceColumns == ["id", "full_name", "email"])
        #expect(choices.targetColumns == ["customer_ref"])

        let plan = ObjectCopyPlan(
            request: Self.request(policy: .appendData),
            createsDatabase: false,
            tableSteps: [Self.step(for: draft)],
            definitionSteps: []
        )
        #expect(plan.isEmpty)
        #expect(plan.awaitsColumnPairing)
    }

    @Test("Choosing another destination drops the pairs chosen for the last one")
    func newDestinationDropsTheMapping() throws {
        let sourceId = UUID()
        let session = Self.session(sourceId: sourceId)
        session.target = Self.endpoint(connectionId: sourceId, database: "archive")
        session.setColumnMapping(["full_name": "name"], for: Self.selection)
        session.cancel()
        #expect(try #require(session.request).columnMappings == [Self.selection.id: ["full_name": "name"]])

        session.target = Self.endpoint(connectionId: sourceId, database: "archive")
        #expect(try #require(session.request).columnMappings.isEmpty == false)

        session.target = Self.endpoint(connectionId: sourceId, database: "reporting")
        #expect(try #require(session.request).columnMappings.isEmpty)
    }

    @Test("A target the object copy refuses points at rows only, which starts from the tables ticked")
    func refusedEngineSuggestsRowsOnly() throws {
        let sourceId = UUID()
        let session = Self.session(sourceId: sourceId)
        session.target = Self.endpoint(connectionId: sourceId, database: "archive")
        #expect(!session.suggestsRowsOnly)
        #expect(session.tableTransfer == nil)

        session.target = Self.dynamo
        #expect(session.suggestsRowsOnly)

        session.choice = .rowsIntoExistingTables
        #expect(!session.suggestsRowsOnly)
        let input = try #require(session.tableTransfer)
        #expect(input.seed == [Self.selection])
        #expect(input.target == Self.dynamo)

        session.choice = .objects(.data)
        #expect(session.content == .data)
        #expect(session.tableTransfer == nil)
    }

    @Test("Tables ticked across schemas reach rows only with their schemas, and a view never does")
    func rowsOnlyKeepsEverySchemaTicked() throws {
        let session = Self.session(sourceId: UUID())
        let people = ObjectCopySelection(kind: .table, name: "people", schema: "public")
        let events = ObjectCopySelection(kind: .table, name: "events", schema: "audit")
        let recent = ObjectCopySelection(kind: .view, name: "recent", schema: "audit")
        session.availableObjects = [people, events, recent]
        session.selectedObjectIds = [people.id, events.id, recent.id]
        session.choice = .rowsIntoExistingTables

        #expect(try #require(session.tableTransfer).seed == [people, events])
    }

    @Test("One of two tables whose names differ only in Unicode form reaches rows only alone")
    func rowsOnlyTakesOnlyTheSpellingTicked() throws {
        let session = Self.session(sourceId: UUID())
        let composed = ObjectCopySelection(kind: .table, name: "caf\u{E9}", schema: "public")
        let decomposed = ObjectCopySelection(kind: .table, name: "cafe\u{301}", schema: "public")
        session.availableObjects = [composed, decomposed]
        session.selectedObjectIds = [decomposed.id]
        session.choice = .rowsIntoExistingTables

        #expect(try #require(session.tableTransfer).seed.map { CatalogName($0.name) } == [CatalogName("cafe\u{301}")])
    }

    @Test("Rows only is the one choice for a source that does not speak SQL, and never one for a duplicate")
    func choicesFollowTheSourceAndTheMode() {
        let mongo = DatabaseEndpoint(
            scope: DatabaseScope(connectionId: UUID(), database: "events", schema: nil),
            connectionName: "Events",
            databaseType: .mongodb,
            safeModeLevel: .silent,
            color: .blue
        )
        let clicked = ObjectCopySelection(kind: .table, name: "clicks", schema: nil)
        let rowsOnly = ObjectCopySession(
            mode: .copyTo,
            source: mongo,
            sourceConnection: DatabaseConnection(id: mongo.connectionId, name: "Events", type: .mongodb),
            preselection: .objects([clicked])
        )
        #expect(rowsOnly.choices == [.rowsIntoExistingTables])
        #expect(rowsOnly.choice == .rowsIntoExistingTables)
        #expect(rowsOnly.tableTransfer?.seed == [clicked])
        rowsOnly.choice = .objects(.data)
        #expect(rowsOnly.choice == .rowsIntoExistingTables)

        let sql = Self.session(sourceId: UUID())
        #expect(sql.choices.count == 4)
        #expect(sql.choice == .objects(.structureAndData))

        let sourceId = UUID()
        let duplicate = ObjectCopySession(
            mode: .duplicateDatabase,
            source: Self.endpoint(connectionId: sourceId, database: "shop"),
            sourceConnection: DatabaseConnection(id: sourceId, name: "Prod", type: .mysql),
            preselection: .wholeScope
        )
        #expect(duplicate.choices == ObjectCopyContent.allCases.map { ObjectCopyChoice.objects($0) })
    }

    @Test("Two selections whose names differ only in Unicode form stay two keys")
    func selectionsKeyByBytes() {
        let composed = ObjectCopySelection(kind: .table, name: "caf\u{E9}", schema: "public")
        let decomposed = ObjectCopySelection(kind: .table, name: "cafe\u{301}", schema: "public")
        #expect(composed != decomposed)
        #expect(Set([composed, decomposed, composed]).count == 2)
        #expect(composed == ObjectCopySelection(kind: .table, name: "caf\u{E9}", schema: "public"))
    }

    @Test("The session sends a pairing and Delete existing rows first only while it adds rows")
    func sessionSendsMappingOnlyWhenAdding() throws {
        let sourceId = UUID()
        let session = ObjectCopySession(
            mode: .copyTo,
            source: DatabaseEndpoint(
                scope: DatabaseScope(connectionId: sourceId, database: "shop", schema: nil),
                connectionName: "Prod",
                databaseType: .mysql,
                safeModeLevel: .silent,
                color: .blue
            ),
            sourceConnection: DatabaseConnection(id: sourceId, name: "Prod", type: .mysql),
            preselection: .wholeScope
        )
        session.availableObjects = [Self.selection]
        session.selectedObjectIds = [Self.selection.id]
        session.target = DatabaseEndpoint(
            scope: DatabaseScope(connectionId: sourceId, database: "archive", schema: nil),
            connectionName: "Prod",
            databaseType: .mysql,
            safeModeLevel: .silent,
            color: .blue
        )
        session.existingPolicy = .appendData
        session.emptiesExistingTables = true
        session.setColumnMapping(["full_name": "name"], for: Self.selection)
        session.cancel()

        let adding = try #require(session.request)
        #expect(adding.columnMappings == [Self.selection.id: ["full_name": "name"]])
        #expect(adding.emptiesExistingTables)

        session.existingPolicy = .replace
        let replacing = try #require(session.request)
        #expect(replacing.columnMappings.isEmpty)
        #expect(!replacing.emptiesExistingTables)
    }

    private static func endpoint(connectionId: UUID, database: String) -> DatabaseEndpoint {
        DatabaseEndpoint(
            scope: DatabaseScope(connectionId: connectionId, database: database, schema: nil),
            connectionName: "Prod",
            databaseType: .mysql,
            safeModeLevel: .silent,
            color: .blue
        )
    }

    private static let dynamo = DatabaseEndpoint(
        scope: DatabaseScope(connectionId: UUID(), database: "events", schema: nil),
        connectionName: "Events",
        databaseType: .dynamodb,
        safeModeLevel: .silent,
        color: .blue
    )

    private static func session(sourceId: UUID) -> ObjectCopySession {
        let session = ObjectCopySession(
            mode: .copyTo,
            source: endpoint(connectionId: sourceId, database: "shop"),
            sourceConnection: DatabaseConnection(id: sourceId, name: "Prod", type: .mysql),
            preselection: .wholeScope
        )
        session.availableObjects = [selection]
        session.selectedObjectIds = [selection.id]
        session.existingPolicy = .appendData
        return session
    }

    private static func step(for draft: ObjectCopyTableDraft) -> ObjectCopyTableStep {
        ObjectCopyTableStep(
            selection: draft.selection,
            dropStatements: [],
            sequenceStatements: [],
            createStatements: [],
            truncateStatements: [],
            columns: draft.targetColumns,
            primaryKeyColumns: [],
            sourceQuery: "",
            targetTable: draft.targetTable,
            targetSchema: nil,
            estimatedRows: nil,
            copiesData: draft.copiesData,
            copiesIdentityColumn: false,
            note: draft.note,
            columnChoices: draft.columnChoices
        )
    }
}
