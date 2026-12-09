import Foundation
import Testing

@testable import TableProModels

@Suite("ColumnInfo empty value")
struct ColumnInfoEmptyValueTests {
    @Test(
        "Dates, numbers, booleans and other typed values have no empty value",
        arguments: [
            "DATETIME", "datetime(6)", "TIMESTAMP", "timestamptz", "DATE", "TIME", "YEAR",
            "INT", "int4", "BIGINT UNSIGNED", "DECIMAL(10,2)", "numeric", "DOUBLE", "MONEY",
            "TINYINT(1)", "BIT", "bool", "JSON", "jsonb", "uuid", "uniqueidentifier", "inet",
            "geometry", "interval", "integer[]", "Nullable(UUID)", "enum('a','b')", "enum('it''s','b')", "BINARY_DOUBLE",
            "timestamp without time zone", "double precision", "Int64", "DateTime64(3)", "FLOAT8",
            "IPv4", "Nullable(IPv6)"
        ]
    )
    func typedColumnsHaveNoEmptyValue(_ typeName: String) {
        #expect(ColumnInfo.holdsEmptyString(typeName: typeName) == false)
    }

    @Test(
        "Character, binary and SET columns, and types this does not know, hold the empty string",
        arguments: [
            "VARCHAR(64)", "character varying", "TEXT", "LONGTEXT", "NVARCHAR(MAX)", "bpchar",
            "citext", "CLOB", "BLOB", "bytea", "VARBINARY(16)", "set('x','y')", "enum('','a')", "enum('a','','b')", "enum('a','')",
            "Nullable(String)", "LowCardinality(String)", "", "USER-DEFINED", "mood", "bit varying"
        ]
    )
    func characterColumnsHoldEmptyValue(_ typeName: String) {
        #expect(ColumnInfo.holdsEmptyString(typeName: typeName))
    }

    @Test(
        "The word NULL, trimmed and in any case, is NULL where the type cannot hold those letters",
        arguments: [
            ("INT", "NULL"), ("DATETIME", "null"), ("numeric", " Null "), ("bool", "NULL"), ("uuid", "NULL"),
            ("integer[]", "NULL"), ("jsonb", "NULL"), ("JSON", "Null"), ("set('a','b')", "NULL"), ("enum('','a')", "NULL"),
            ("Nullable(IPv4)", "NULL"), ("Nullable(Enum8('a' = 1, 'b' = 2))", "NULL")
        ]
    )
    func nullWordIsNull(_ typeName: String, _ text: String) {
        #expect(ColumnInfo.readsAsNull(text, typeName: typeName))
    }

    @Test(
        "A type that can hold the word NULL keeps it",
        arguments: [
            ("VARCHAR(10)", "NULL"), ("TEXT", "null"), ("bytea", "NULL"), ("USER-DEFINED", "NULL"), ("jsonb", "null"),
            ("JSON", " null "), ("enum('NULL','a')", "NULL"), ("set('null','b')", "NULL"),
            ("Enum16('NULL' = 1)", "null"), ("enum(' NULL ','a')", " NULL "), ("INT", "NULLS"), ("INT", "")
        ]
    )
    func nullWordStaysText(_ typeName: String, _ text: String) {
        #expect(ColumnInfo.readsAsNull(text, typeName: typeName) == false)
    }

    @Test("A column a catalog names longtext but the result calls JSON keeps JSON's own null")
    func jsonByResultKeepsItsNull() {
        #expect(ColumnInfo.readsAsNull("null", typeName: "longtext", isJSON: true) == false)
        #expect(ColumnInfo.readsAsNull("NULL", typeName: "longtext", isJSON: true))
    }

    @Test("The property reads the column's own type name")
    func propertyReadsTypeName() {
        #expect(ColumnInfo(name: "deleted_at", typeName: "DATETIME", ordinalPosition: 0).holdsEmptyString == false)
        #expect(ColumnInfo(name: "name", typeName: "VARCHAR(64)", ordinalPosition: 1).holdsEmptyString)
    }

    @Test("An enum read with its labels takes the word NULL as NULL unless a label spells it, and '' only as a label")
    func labelsDecideForAnEnum() {
        let status = ColumnInfo(name: "status", typeName: "USER-DEFINED", allowedValues: ["open", "closed"])
        let marked = ColumnInfo(name: "mark", typeName: "USER-DEFINED", allowedValues: ["NULL", "", "a"])

        #expect(status.readsAsNull(" null "))
        #expect(!status.readsAsNull("open"))
        #expect(!status.holdsEmptyString)
        #expect(!marked.readsAsNull("NULL"))
        #expect(marked.holdsEmptyString)
        #expect(!ColumnInfo(name: "t", typeName: "USER-DEFINED").readsAsNull("NULL"))
    }
}
