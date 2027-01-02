import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct CompareVisibilityTests {
    private let partial = CatalogVisibility(
        tables: .partial, routines: .partial, triggers: .partial, partlyShown: .tables([CatalogName("orders")])
    )

    private func result(
        _ status: TableDiffStatus,
        kind: CompareObjectKind = .table,
        changes: [SchemaChange] = []
    ) -> CompareObjectResult {
        CompareObjectResult(
            identity: CompareObjectIdentity(kind: kind, schema: nil, name: "orders"), status: status, changes: changes
        )
    }

    private func read(_ name: String) -> TableStructureRead {
        TableStructureRead(
            table: PluginTableInfo(name: name, type: "TABLE"),
            columns: [PluginColumnInfo(name: "id", dataType: "int")],
            indexes: [], foreignKeys: [], metadata: nil, failure: nil
        )
    }

    private func column(_ name: String) -> EditableColumnDefinition {
        EditableColumnDefinition(
            id: UUID(), name: name, dataType: "int", isNullable: true, defaultValue: nil,
            autoIncrement: false, unsigned: false, comment: nil, collation: nil,
            onUpdate: nil, charset: nil, extra: nil, isPrimaryKey: false
        )
    }

    @Test("Nothing is dropped for being missing from a source that may not show it", arguments: CompareObjectKind.compared)
    func dropsAreRefused(kind: CompareObjectKind) throws {
        let settled = CompareVisibility(source: partial).settling(result(.onlyInTarget, kind: kind))

        #expect(settled.availableActions == [.skip])
        #expect(settled.suggestedAction == .skip)
        #expect(settled.notes == [try #require(settled.scriptRefusal)])
    }

    @Test("Nothing is created for being missing from a target that may not show it", arguments: CompareObjectKind.compared)
    func createsAreRefused(kind: CompareObjectKind) {
        #expect(CompareVisibility(target: partial).settling(result(.onlyInSource, kind: kind)).availableActions == [.skip])
    }

    @Test("Two sides shown whole keep every action")
    func wholeSides() {
        #expect(CompareVisibility().settling(result(.onlyInTarget)).suggestedAction == .drop)
        #expect(CompareVisibility().settling(result(.onlyInSource)).suggestedAction == .create)
        #expect(CompareVisibility(target: partial).settling(result(.onlyInTarget)).suggestedAction == .drop)
        #expect(CompareVisibility(source: partial).settling(result(.onlyInSource)).suggestedAction == .create)
    }

    @Test("An engine that can't be asked drops no table and no column, and still creates and adds")
    func unknownSides() {
        let visibility = CompareVisibility(source: .unknown, target: .unknown)

        #expect(visibility.settling(result(.onlyInTarget)).suggestedAction == .skip)
        #expect(visibility.settling(result(.onlyInSource)).suggestedAction == .create)
        #expect(visibility.settling(result(.differs, changes: [.deleteColumn(column("a"))])).suggestedAction == .skip)
        #expect(visibility.settling(result(.differs, changes: [.addColumn(column("a"))])).suggestedAction == .alter)
    }

    @Test("A table shown in part is left out with the reason of its side")
    func partlyShownTables() {
        let source = CompareVisibility(source: partial)
        let target = CompareVisibility(target: partial)

        #expect(source.sourceRead(read("orders")).failure == CompareVisibility.partOfSourceTable)
        #expect(source.sourceRead(read("orders")).snapshot == nil)
        #expect(source.sourceRead(read("users")).failure == nil)
        #expect(source.targetRead(read("orders")).failure == nil)
        #expect(target.targetRead(read("orders")).failure == CompareVisibility.partOfTargetTable)
        #expect(CompareVisibility(source: .unanswered).sourceRead(read("users")).failure != nil)
    }
}
