import TableProDuckDBCore
import Testing

struct DuckDBSearchPathTests {
    @Test("A path of one entry is what a USE puts back", arguments: ["", "main", "db.s1", "\"a,b\".main", " od.\"x,y\""])
    func oneEntry(value: String) {
        #expect(!DuckDBSearchPath.holdsSeveralEntries(value))
        #expect(DuckDBSearchPath.restoreStatement(value) == nil)
    }

    @Test("A path of several entries is set back whole, as DuckDB reported it")
    func severalEntries() {
        #expect(DuckDBSearchPath.restoreStatement("s1,s2") == "SET search_path = 's1,s2'")
        #expect(DuckDBSearchPath.restoreStatement(" od.\"x,y\",a.s1") == "SET search_path = ' od.\"x,y\",a.s1'")
        #expect(DuckDBSearchPath.restoreStatement("o'k.main,main") == "SET search_path = 'o''k.main,main'")
    }

    @Test("No path read means nothing to put back")
    func unread() {
        #expect(DuckDBSearchPath.restoreStatement(nil) == nil)
    }
}
