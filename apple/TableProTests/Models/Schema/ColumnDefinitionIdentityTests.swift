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

    // PostgreSQL reads a seed and an increment, Oracle and SAP HANA only the kind, Spanner no options at all.
    private static let kindReads: [(IdentityKind, PluginIdentityOptions?)] = [
        (.always, PluginIdentityOptions(seed: "1", increment: "1", kind: .always)),
        (.byDefault, PluginIdentityOptions(seed: "", increment: "", kind: .byDefault)),
        (.always, nil),
    ]

    @Test("A column read with only an identity kind is auto increment and keeps the kind", arguments: Self.kindReads)
    func identityKindAloneIsAutoIncrement(kind: IdentityKind, identity: PluginIdentityOptions?) {
        let column = EditableColumnDefinition.from(ColumnInfo(
            name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true,
            identityKind: kind, identity: identity
        ))
        #expect(column.autoIncrement)
        #expect(column.toPlugin().autoIncrement)
        #expect(column.toPlugin().identity == identity)
    }

    @Test("A column with no kind, no IDENTITY and no auto_increment stays plain")
    func plainColumnStaysPlain() {
        let column = EditableColumnDefinition.from(ColumnInfo(
            name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true, defaultValue: "nextval('s')"
        ))
        #expect(!column.autoIncrement)
    }

    @Test("A clipboard written before the kind was copied pastes with the seed and increment and no kind")
    func clipboardWithoutKindDecodes() throws {
        let json = """
            {"id":"6F1D2C3B-0000-4000-8000-000000000001","name":"id","dataType":"int","isNullable":false,\
            "autoIncrement":true,"unsigned":false,"isPrimaryKey":true,"identity":{"seed":"1000","increment":"5"}}
            """
        let column = try JSONDecoder().decode(EditableColumnDefinition.self, from: Data(json.utf8))
        #expect(column.identity == PluginIdentityOptions(seed: "1000", increment: "5", kind: nil))
    }

    @Test("A column copied to the clipboard is pasted with its kind")
    func clipboardKeepsTheKind() throws {
        let identity = PluginIdentityOptions(seed: "1", increment: "1", kind: .byDefault)
        let column = EditableColumnDefinition.from(ColumnInfo(
            name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true,
            identityKind: .byDefault, identity: identity
        ))
        let data = try JSONEncoder().encode(column)
        #expect(try JSONDecoder().decode(EditableColumnDefinition.self, from: data).identity == identity)
    }

    @Test("Dropping the seed and increment for another engine keeps the kind")
    func droppedOptionsKeepTheKind() {
        var column = EditableColumnDefinition.from(ColumnInfo(
            name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true, identityKind: .always,
            identity: PluginIdentityOptions(seed: "1000", increment: "5", kind: .always)
        ))
        column.dropIdentityOptions()
        #expect(column.identity == PluginIdentityOptions(seed: "", increment: "", kind: .always))

        var noKind = loaded()
        noKind.dropIdentityOptions()
        #expect(noKind.identity == nil)
    }

    @Test("Generated by default changes only an ALWAYS kind")
    func generatedByDefault() {
        let always = EditableColumnDefinition.from(ColumnInfo(
            name: "id", dataType: "integer", isNullable: false, isPrimaryKey: true, identityKind: .always,
            identity: PluginIdentityOptions(seed: "10", increment: "2", kind: .always)
        ))
        #expect(
            always.generatedByDefault().identity == PluginIdentityOptions(seed: "10", increment: "2", kind: .byDefault)
        )
        let withoutKind = loaded()
        #expect(withoutKind.generatedByDefault() == withoutKind)
    }
}

struct ColumnDefinitionInvisibleTests {
    private var hidden: EditableColumnDefinition {
        .from(ColumnInfo(
            name: "my_row_id", dataType: "BIGINT", isNullable: false, isPrimaryKey: true, isInvisible: true
        ))
    }

    @Test("An invisible column stays invisible through an edit and back to the driver")
    func structureKeepsInvisible() {
        var edited = hidden
        edited.comment = "key"
        #expect(edited.isInvisible)
        #expect(edited.toPlugin().isInvisible)
        #expect(edited.toColumnInfo().isInvisible)
    }

    @Test("A column copied to the clipboard stays invisible, and an older clipboard decodes as visible")
    func clipboardKeepsInvisible() throws {
        let copied = try JSONEncoder().encode(hidden)
        #expect(try JSONDecoder().decode(EditableColumnDefinition.self, from: copied).isInvisible)

        let older = try JSONEncoder().encode(EditableColumnDefinition.placeholder())
        #expect(!String(decoding: older, as: UTF8.self).contains("isInvisible"))
        #expect(try !JSONDecoder().decode(EditableColumnDefinition.self, from: older).isInvisible)
    }

    @Test("A paste keeps a column invisible only in the same kind of database")
    func pasteIntoAnotherEngineIsVisible() {
        #expect(hidden.pasted(from: .mysql, into: .mysql, showsExpression: true).isInvisible)
        #expect(!hidden.pasted(from: .mysql, into: .postgresql, showsExpression: true).isInvisible)
    }
}
