import TableProOracleCore
import Testing

struct OracleStatementTerminatorTests {
    @Test("A definition loses the terminator a script puts after it", arguments: [
        ("ALTER TABLE \"T\" MODIFY (\"A\" NUMBER);", "ALTER TABLE \"T\" MODIFY (\"A\" NUMBER)"),
        ("COMMENT ON COLUMN \"T\".\"A\" IS 'a;';", "COMMENT ON COLUMN \"T\".\"A\" IS 'a;'"),
        ("create unique index i on t (a);\n", "create unique index i on t (a)"),
        ("DROP INDEX \"I\"", "DROP INDEX \"I\""),
    ])
    func definitions(statement: String, sent: String) {
        #expect(OracleStatementTerminator.removed(from: statement) == sent)
    }

    @Test("A PL/SQL unit keeps the semicolon that ends it", arguments: [
        "BEGIN NULL; END;",
        "DECLARE x NUMBER; BEGIN NULL; END;",
        "CREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;",
        "CREATE TRIGGER t BEFORE INSERT ON u BEGIN NULL; END;",
        "CREATE FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END;",
    ])
    func units(statement: String) {
        #expect(OracleStatementTerminator.removed(from: statement) == statement)
    }
}
