import TableProDuckDBCore
import Testing

struct DuckDBGeneratedColumnsTests {
    private func expressions(_ sql: String) -> [String: String] {
        var named: [String: String] = [:]
        for (name, expression) in DuckDBGeneratedColumns.expressions(inCreateStatement: sql) {
            named[String(decoding: name, as: UTF8.self)] = expression // swiftlint:disable:this optional_data_string_conversion
        }
        return named
    }

    @Test("Generated columns are found in the text DuckDB 2.0 keeps, with their own expressions")
    func expressionsAreRead() {
        let sql = """
            CREATE TABLE s."we(ird"(a INTEGER PRIMARY KEY, b VARCHAR DEFAULT('generated always as'), \
            Twice INTEGER GENERATED ALWAYS AS((a * 2)), "q""d, x" VARCHAR GENERATED ALWAYS AS(concat(b, ')', '(')), \
            d DECIMAL(10,2) GENERATED ALWAYS AS(CAST(a AS DECIMAL(10,2))), f ENUM('a,b', 'as'), \
            CHECK((a > 0)), FOREIGN KEY (a) REFERENCES p(id));
            """
        #expect(expressions(sql) == [
            "Twice": "(a * 2)",
            #"q"d, x"#: "concat(b, ')', '(')",
            "d": "CAST(a AS DECIMAL(10,2))",
        ])
    }

    @Test("Columns named after the clause are not generated")
    func namesAreNotTheClause() {
        let sql = """
            CREATE TABLE t("generated" INTEGER, "always" INTEGER, st STRUCT("generated" INTEGER, "as" INTEGER), \
            x INTEGER GENERATED ALWAYS AS(("generated" + "always")));
            """
        #expect(expressions(sql) == ["x": #"("generated" + "always")"#])
    }

    @Test("Two names String equates stay apart")
    func namesAreComparedByBytes() {
        let sql = "CREATE TABLE t(\"e\u{301}\" INTEGER, \"\u{E9}\" INTEGER GENERATED ALWAYS AS(1));"
        #expect(DuckDBGeneratedColumns.expressions(inCreateStatement: sql) == [Array("\u{E9}".utf8): "1"])
    }

    @Test("A table without one, and text that is not a table, have none", arguments: [
        "CREATE TABLE t(a INTEGER DEFAULT(3), b VARCHAR);", "", "CREATE TABLE t(x INTEGER GENERATED ALWAYS AS((a"
    ])
    func noneFound(sql: String) {
        #expect(expressions(sql).isEmpty)
    }
}
