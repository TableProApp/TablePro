import Foundation
import Testing

@testable import TableProDamengCore

struct DamengRowWriteStatementsTests {
    private let table = "\"S\".\"T\""

    private func literal(_ text: String) -> String {
        "'" + text.replacingOccurrences(of: "'", with: "''") + "'"
    }

    // MARK: - Insert

    @Test func insertNamesOnlyTheColumnsItWrites() {
        let sql = DamengRowWriteStatements.insert(
            table: table, columns: ["\"a\"", "\"b\""], values: ["?", "SYSDATE"], defaultedColumn: "\"c\""
        )
        #expect(sql == "INSERT INTO \"S\".\"T\" (\"a\", \"b\") VALUES (?, SYSDATE)")
    }

    // DEFAULT VALUES fails with -2723 on a table with an identity and a defaulted column, so the defaulted one is named.
    @Test func aRowOfDefaultsNamesADefaultedColumn() {
        let sql = DamengRowWriteStatements.insert(table: table, columns: [], values: [], defaultedColumn: "\"name\"")
        #expect(sql == "INSERT INTO \"S\".\"T\" (\"name\") VALUES (DEFAULT)")
    }

    @Test func aRowOfServerFilledColumnsTakesDefaultValues() {
        let sql = DamengRowWriteStatements.insert(table: table, columns: [], values: [], defaultedColumn: nil)
        #expect(sql == "INSERT INTO \"S\".\"T\" DEFAULT VALUES")
    }

    // MARK: - Identity-preserving insert

    @Test func identityInsertSwitchesOnAroundTheInsertAndOffOnEveryPath() throws {
        let sql = DamengRowWriteStatements.identityPreservingInsert(
            table: table, columns: ["\"Id\"", "\"name\""], values: ["?", "?"], literal: literal
        )
        let on = "EXECUTE IMMEDIATE 'SET IDENTITY_INSERT \"S\".\"T\" ON'"
        let off = "EXECUTE IMMEDIATE 'SET IDENTITY_INSERT \"S\".\"T\" OFF'"
        let insert = "INSERT INTO \"S\".\"T\" (\"Id\", \"name\") VALUES (?, ?);"
        #expect(sql.hasPrefix("BEGIN"))
        #expect(sql.hasSuffix("END;"))
        let onAt = try #require(sql.range(of: on))
        let insertAt = try #require(sql.range(of: insert))
        #expect(onAt.lowerBound < insertAt.lowerBound)
        #expect(sql.components(separatedBy: off).count - 1 == 2)
        #expect(sql.components(separatedBy: "IF SQLCODE <> -2717 THEN RAISE; END IF;").count - 1 == 2)
        #expect(sql.contains("\(off); EXCEPTION WHEN OTHERS THEN NULL; END;"))
    }

    @Test func identityInsertEscapesTheTableInsideTheDynamicStatement() {
        let sql = DamengRowWriteStatements.identityPreservingInsert(
            table: "\"S\".\"O'Brien\"", columns: ["\"a\""], values: ["?"], literal: literal
        )
        #expect(sql.contains("EXECUTE IMMEDIATE 'SET IDENTITY_INSERT \"S\".\"O''Brien\" ON'"))
        #expect(sql.contains("INSERT INTO \"S\".\"O'Brien\" (\"a\") VALUES (?);"))
    }

    // MARK: - Large objects

    @Test("Large object types are never compared", arguments: [
        "BLOB", "IMAGE", "LONGVARBINARY", "CLOB", "TEXT", "LONGVARCHAR", "NCLOB", "BFILE", "text", " Clob "
    ])
    func largeObject(typeName: String) {
        #expect(DamengRowWriteStatements.isLargeObject(typeName: typeName))
    }

    @Test("Other types compare", arguments: ["VARCHAR(10)", "VARBINARY", "BINARY(4)", "INT", "TEXTUAL", "CHAR"])
    func comparable(typeName: String) {
        #expect(!DamengRowWriteStatements.isLargeObject(typeName: typeName))
    }
}
