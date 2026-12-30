import Foundation
import TableProPluginKit
import Testing

struct PluginColumnIdentityTests {
    private static let identity = PluginIdentityOptions(seed: "1000", increment: "5")

    @Test("A column's seed and increment round-trip through JSON encoding")
    func identityRoundTrip() throws {
        let original = PluginColumnInfo(
            name: "id",
            dataType: "int",
            identityKind: .always,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: nil,
            columnCheck: nil,
            identity: Self.identity
        )
        let decoded = try JSONDecoder().decode(PluginColumnInfo.self, from: JSONEncoder().encode(original))
        #expect(decoded.identity == Self.identity)
        #expect(decoded.identityKind == .always)
    }

    @Test("A payload written before the seed and increment existed decodes with none")
    func legacyPayloadDecodesToNil() throws {
        let legacyJson = Data("""
        {
            "name": "id",
            "dataType": "int",
            "isNullable": false,
            "isPrimaryKey": true,
            "identityKind": "ALWAYS",
            "isGenerated": false
        }
        """.utf8)
        let decoded = try JSONDecoder().decode(PluginColumnInfo.self, from: legacyJson)
        #expect(decoded.identity == nil)
        #expect(decoded.isIdentity)
    }

    @Test("An invisible column round-trips through JSON encoding, and an older payload says nothing about it")
    func invisibleRoundTrip() throws {
        var original = PluginColumnInfo(name: "my_row_id", dataType: "BIGINT")
        #expect(original.isInvisible == nil)
        original.isInvisible = true
        let encoded = try JSONEncoder().encode(original)
        #expect(try JSONDecoder().decode(PluginColumnInfo.self, from: encoded).isInvisible == true)

        let legacyJson = Data("""
        {
            "name": "id",
            "dataType": "int",
            "isNullable": false,
            "isPrimaryKey": true,
            "isGenerated": false
        }
        """.utf8)
        #expect(try JSONDecoder().decode(PluginColumnInfo.self, from: legacyJson).isInvisible == nil)
        #expect(!PluginColumnDefinition(name: "id", dataType: "int").isInvisible)
    }

    @Test("The initializers published before the seed and increment still resolve, and set none")
    func olderInitializersLeaveItNil() {
        let column = PluginColumnInfo(
            name: "id",
            dataType: "int",
            identityKind: .always,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            classificationTypeName: nil,
            columnCheck: "id > 0"
        )
        #expect(column.identity == nil)
        #expect(column.columnCheck == "id > 0")
        #expect(PluginColumnInfo(name: "id", dataType: "int").identity == nil)

        let definition = PluginColumnDefinition(
            name: "id",
            dataType: "int",
            autoIncrement: true,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            columnCheck: "id > 0"
        )
        #expect(definition.identity == nil)
        #expect(definition.columnCheck == "id > 0")
        #expect(PluginColumnDefinition(name: "id", dataType: "int").identity == nil)
    }

    @Test("A column definition carries the seed and increment it was given")
    func definitionCarriesTheIdentity() {
        let definition = PluginColumnDefinition(
            name: "id",
            dataType: "int",
            autoIncrement: true,
            generationExpression: nil,
            generationKind: nil,
            ddlSpelling: nil,
            ddlDefault: nil,
            ddlGenerationExpression: nil,
            ddlCollation: nil,
            columnCheck: nil,
            identity: Self.identity
        )
        #expect(definition.identity == Self.identity)
    }
}
