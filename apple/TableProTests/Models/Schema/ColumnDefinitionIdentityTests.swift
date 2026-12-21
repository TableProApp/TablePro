//
//  ColumnDefinitionIdentityTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct ColumnDefinitionIdentityTests {
    private static let identity = PluginIdentityOptions(seed: "1000", increment: "5")

    private func loaded() -> EditableColumnDefinition {
        EditableColumnDefinition.from(ColumnInfo(
            name: "id",
            dataType: "int",
            isNullable: false,
            isPrimaryKey: true,
            extra: "IDENTITY",
            identityKind: .always,
            identity: Self.identity
        ))
    }

    @Test("The seed and increment travel from the column read to the DDL writer, back, and through a duplicate")
    func carriesThroughConversions() {
        let column = loaded()
        #expect(column.identity == Self.identity)
        #expect(column.toPlugin().identity == Self.identity)
        #expect(column.toColumnInfo().identity == Self.identity)
        #expect(column.withNewIdentity().toPlugin().identity == Self.identity)
    }

    @Test("Turning auto increment off drops them, and turning it back on restores the loaded column")
    func autoIncrementOffDropsThem() {
        let original = loaded()
        var edited = original
        edited.autoIncrement = false
        #expect(edited.identity == nil)
        #expect(edited.toPlugin().identity == nil)
        #expect(edited.toColumnInfo().identity == nil)
        edited.autoIncrement = true
        #expect(edited == original)
        #expect(edited.toPlugin().identity == Self.identity)
    }

    @Test("A column the user adds states no seed or increment")
    func addedColumnHasNone() {
        var column = EditableColumnDefinition.placeholder()
        column.autoIncrement = true
        #expect(column.toPlugin().autoIncrement)
        #expect(column.toPlugin().identity == nil)
    }

    @Test("A column copied to the clipboard is pasted with its seed and increment")
    func clipboardKeepsThem() throws {
        let data = try JSONEncoder().encode([loaded()])
        let decoded = try JSONDecoder().decode([EditableColumnDefinition].self, from: data)
        #expect(decoded.first?.withNewIdentity().toPlugin().identity == Self.identity)
    }

    @Test("A clipboard written before they were copied pastes with none")
    func olderClipboardHasNone() throws {
        var column = EditableColumnDefinition.placeholder()
        column.autoIncrement = true
        let data = try JSONEncoder().encode(column)
        let json = try #require(String(bytes: data, encoding: .utf8))
        #expect(!json.contains("identity"))
        #expect(try JSONDecoder().decode(EditableColumnDefinition.self, from: data).identity == nil)
    }
}
