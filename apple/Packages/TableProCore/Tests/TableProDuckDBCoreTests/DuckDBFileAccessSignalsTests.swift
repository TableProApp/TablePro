import TableProDuckDBCore
import Testing

struct DuckDBFileAccessSignalsTests {
    @Test("DuckDB's refusal of a path outside the allowed lists is a refusal, and no other text is")
    func refusalIsDuckDBsOwnText() {
        #expect(DuckDBFileAccessRefusal.matches(
            #"Permission Error: Cannot access file "/data/orders.csv" - file system operations are disabled by configuration"#
        ))
        #expect(!DuckDBFileAccessRefusal.matches("Catalog Error: Table with name t does not exist!"))
        #expect(!DuckDBFileAccessRefusal.matches(""))
        #expect(!DuckDBFileAccessRefusal.matches(nil))
    }

    @Test("The picked paths come back as sent, quotes and non-ASCII names included")
    func pathsRoundTrip() {
        let paths = ["/tmp/sales-export's", "/Users/me/Café/backup.duckdb", #"/tmp/a"b"#]
        #expect(DuckDBHostChosenPaths.paths(in: DuckDBHostChosenPaths.value(for: paths)) == paths)
    }

    @Test("A value that is no list of paths names none")
    func malformedValueNamesNoPath() {
        #expect(DuckDBHostChosenPaths.paths(in: "/tmp/backup") == nil)
        #expect(DuckDBHostChosenPaths.paths(in: #"{"path": "/tmp"}"#) == nil)
        #expect(DuckDBHostChosenPaths.paths(in: "[]")?.isEmpty == true)
    }
}
