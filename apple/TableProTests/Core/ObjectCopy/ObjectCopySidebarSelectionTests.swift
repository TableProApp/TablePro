//
//  ObjectCopySidebarSelectionTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct ObjectCopySidebarSelectionTests {
    private static func ref(
        _ name: String,
        type: TableInfo.TableType = .table,
        database: String? = "app",
        schema: String? = "public"
    ) -> DatabaseTreeTableRef {
        DatabaseTreeTableRef(
            database: database,
            schema: schema,
            table: TableInfo(name: name, type: type, rowCount: nil, schema: schema)
        )
    }

    private static func selection(_ refs: Set<DatabaseTreeTableRef>) -> ObjectCopySidebarSelection? {
        ObjectCopySidebarSelection(refs, browsedDatabase: "app", browsedSchema: "public")
    }

    @Test("Nothing selected is no selection, so the caller offers everything")
    func emptySelection() {
        #expect(Self.selection([]) == nil)
    }

    @Test("Only the selected objects are taken, each with its kind")
    func takesTheSelectedObjects() throws {
        let selection = try #require(Self.selection([Self.ref("orders"), Self.ref("summary", type: .view)]))
        #expect(selection.database == "app")
        #expect(selection.schema == "public")
        #expect(selection.objects == [
            ObjectCopySelection(kind: .table, name: "orders", schema: "public"),
            ObjectCopySelection(kind: .view, name: "summary", schema: "public")
        ])
    }

    @Test("An engine without schemas copies from the browsed database")
    func noSchema() throws {
        let selection = try #require(ObjectCopySidebarSelection(
            [Self.ref("Album", database: nil, schema: nil)], browsedDatabase: "Chinook.sqlite", browsedSchema: nil
        ))
        #expect(selection.database == "Chinook.sqlite")
        #expect(selection.schema == nil)
        #expect(selection.objects.map(\.name) == ["Album"])
    }

    @Test("A selection across schemas keeps the browsed one")
    func browsedSchemaWins() throws {
        let selection = try #require(Self.selection([Self.ref("orders"), Self.ref("audit", schema: "admin")]))
        #expect(selection.schema == "public")
        #expect(selection.objects.map(\.name) == ["orders"])
    }

    @Test("A selection outside the browsed schema is copied from its own")
    func otherSchema() throws {
        let selection = try #require(Self.selection([
            Self.ref("runs", schema: "jobs"), Self.ref("audit", database: "logs", schema: "admin")
        ]))
        #expect(selection.database == "app")
        #expect(selection.schema == "jobs")
        #expect(selection.objects.map(\.name) == ["runs"])
    }

    // An empty list ticks nothing. Falling back to every object would put tables nobody chose in reach of Replace.
    @Test("A selection a copy can't write ticks nothing")
    func nothingCopyable() throws {
        let selection = try #require(Self.selection([Self.ref("remote", type: .foreignTable)]))
        #expect(selection.objects.isEmpty)
    }
}
