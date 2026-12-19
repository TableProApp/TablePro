import Foundation
import Testing

@testable import TableProDamengCore

struct DamengDDLIndexesTests {
    private func quote(_ name: String) -> String {
        "\"" + name.replacingOccurrences(of: "\"", with: "\"\"") + "\""
    }

    private func render(_ rows: [DamengDDLIndexes.Row]) throws -> [String] {
        try DamengDDLIndexes.createStatements(rows: rows, schema: "S", table: "T", quote: quote)
    }

    // MARK: - From the catalog

    @Test func catalogRowsGroupByIndexInArrivalOrder() throws {
        let statements = try render([
            .init(name: "IX_B", isUnique: false, column: "b"),
            .init(name: "IX_A", isUnique: true, column: "a1"),
            .init(name: "IX_A", isUnique: true, column: "a2")
        ])
        #expect(statements == [
            "CREATE INDEX \"S\".\"IX_B\" ON \"S\".\"T\" (\"b\");",
            "CREATE UNIQUE INDEX \"S\".\"IX_A\" ON \"S\".\"T\" (\"a1\", \"a2\");"
        ])
    }

    @Test func descendingColumnKeepsItsOrder() throws {
        let statements = try render([
            .init(name: "IX", isUnique: false, column: "a", isDescending: true),
            .init(name: "IX", isUnique: false, column: "b")
        ])
        #expect(statements == ["CREATE INDEX \"S\".\"IX\" ON \"S\".\"T\" (\"a\" DESC, \"b\");"])
    }

    @Test func foreignKeyHelperAndSystemClusterAreLeftOut() throws {
        let statements = try render([
            .init(name: "INDEX33555762", isUnique: false, column: "fk", indexType: "VIRTUAL"),
            .init(name: "INDEX33555000", isUnique: false, column: "k", indexType: "CLUSTER", isGenerated: true),
            .init(name: "IX_CL", isUnique: false, column: "k", indexType: "CLUSTER")
        ])
        #expect(statements == ["CREATE CLUSTER INDEX \"S\".\"IX_CL\" ON \"S\".\"T\" (\"k\");"])
    }

    @Test func uniqueConstraintIndexIsKept() throws {
        let statements = try render([
            .init(
                name: "INDEX33555761", isUnique: true, column: "Uq", isGenerated: true,
                definition: "The index created by system is forbidden to indexdef."
            )
        ])
        #expect(statements == ["CREATE UNIQUE INDEX \"S\".\"INDEX33555761\" ON \"S\".\"T\" (\"Uq\");"])
    }

    @Test func functionBasedIndexWithoutADefinitionFailsTheScript() {
        #expect(throws: DamengTableDDLError.unwritableIndex(name: "IX_FUNC")) {
            try render([
                .init(name: "IX_FUNC", isUnique: true, column: "Pid", isDescending: true, indexType: "FUNCTION-BASED NORMAL")
            ])
        }
    }

    // MARK: - From INDEXDEF

    @Test func definitionKeysAreKeptVerbatim() throws {
        let statements = try render([
            .init(
                name: "IX_MIX", isUnique: true, column: "A", isDescending: true, indexType: "FUNCTION-BASED NORMAL",
                definition: "CREATE UNIQUE  INDEX \"IX_MIX\" ON \"SYSDBA\".\"T\"(\"Nm\",ABS(\"A\") DESC) STORAGE(ON \"MAIN\", CLUSTERBTR) ;"
            ),
            .init(
                name: "IX_MIX", isUnique: true, column: "Nm", indexType: "FUNCTION-BASED NORMAL",
                definition: "CREATE UNIQUE  INDEX \"IX_MIX\" ON \"SYSDBA\".\"T\"(\"Nm\",ABS(\"A\") DESC) STORAGE(ON \"MAIN\", CLUSTERBTR) ;"
            )
        ])
        #expect(statements == ["CREATE UNIQUE INDEX \"S\".\"IX_MIX\" ON \"S\".\"T\" (\"Nm\",ABS(\"A\") DESC);"])
    }

    @Test func definitionWithAQuotedNameAndClusterModifier() {
        let quoted = DamengDDLIndexes.definitionParts(
            "CREATE UNIQUE  INDEX \"IX_Q\"\"x\" ON \"SYSDBA\".\"T\"(\"Uq\" DESC,\"A\" ASC) STORAGE(ON \"MAIN\", CLUSTERBTR) ;"
        )
        #expect(quoted?.modifiers == ["UNIQUE"])
        #expect(quoted?.keys == "\"Uq\" DESC,\"A\" ASC")

        let cluster = DamengDDLIndexes.definitionParts(
            "CREATE CLUSTER  INDEX \"IX_CL\" ON \"SYSDBA\".\"CL\"(\"k\" ASC) STORAGE(ON \"MAIN\", CLUSTERBTR) ;"
        )
        #expect(cluster?.modifiers == ["CLUSTER"])
        #expect(cluster?.keys == "\"k\" ASC")
    }

    @Test func parenthesesInsideNamesAndLiteralsDoNotEndTheKeys() {
        let parts = DamengDDLIndexes.definitionParts(
            "CREATE INDEX \"I\" ON \"S\".\"T\"(\"a)b\", NVL(\"c\", ')')) STORAGE(ON \"MAIN\") ;"
        )
        #expect(parts?.keys == "\"a)b\", NVL(\"c\", ')')")
    }

    @Test func anythingButACreateIndexHasNoParts() {
        #expect(DamengDDLIndexes.definitionParts("The index created by system is forbidden to indexdef.") == nil)
        #expect(DamengDDLIndexes.definitionParts("CREATE TABLE \"T\" (\"a\" INT)") == nil)
        #expect(DamengDDLIndexes.definitionParts("CREATE INDEX \"I\" ON \"T\"(\"a\"") == nil)
        #expect(DamengDDLIndexes.definitionParts("") == nil)
    }

    // MARK: - Structure editor

    @Test func editorIndexQuotesColumnsAndParenthesisesExpressions() {
        let sql = DamengDDLIndexes.createIndex(
            name: "IX_E", table: "\"S\".\"T\"", columns: ["UPPER(\"Nm\")", "B"], expressions: ["UPPER(\"Nm\")"],
            isUnique: false, methodAndKeys: nil, quote: quote
        )
        #expect(sql == "CREATE INDEX \"IX_E\" ON \"S\".\"T\" ((UPPER(\"Nm\")), \"B\")")
    }

    @Test func editorIndexWritesTheServersKeyListAsItCame() {
        let sql = DamengDDLIndexes.createIndex(
            name: "IX", table: "\"S\".\"T\"", columns: ["A"], expressions: [], isUnique: true,
            methodAndKeys: "(\"Nm\",ABS(\"A\") DESC)", quote: quote
        )
        #expect(sql == "CREATE UNIQUE INDEX \"IX\" ON \"S\".\"T\" (\"Nm\",ABS(\"A\") DESC)")
    }
}
