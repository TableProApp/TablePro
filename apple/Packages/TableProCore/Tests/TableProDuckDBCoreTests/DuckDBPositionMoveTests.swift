import TableProDuckDBCore
import Testing

struct DuckDBPositionMoveTests {
    // Each moved where unqualified names resolve on DuckDB 1.5.4.
    @Test("USE, SET, PRAGMA and RESET may move the session", arguments: [
        "USE s2",
        "use other.o2;",
        "SET schema = 's2'",
        "SET search_path = 's2,main'",
        "PRAGMA schema = 's2'",
        "RESET search_path",
        "RESET ALL",
        "SELECT 1; USE s2",
        "DETACH other",
        "DROP SCHEMA team CASCADE",
        "USE\u{00A0}s2",
        "USE\u{200B}s2",
        "SELECT 1;\u{3000}SET schema = 's2'",
    ])
    func moves(sql: String) {
        #expect(DuckDBPositionMove.mayMove(after: sql))
    }

    @Test("A statement without those words leaves the session where it is", arguments: [
        "SELECT * FROM users",
        "INSERT INTO reset_log VALUES (1)",
        "SELECT dropped FROM drops",
        "SELECT user_settings, used FROM t",
        "CREATE TABLE set1 (a INT)",
        "",
    ])
    func stays(sql: String) {
        #expect(!DuckDBPositionMove.mayMove(after: sql))
    }
}
