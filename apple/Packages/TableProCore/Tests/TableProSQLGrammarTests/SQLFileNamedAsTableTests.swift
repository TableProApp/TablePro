import Foundation
import TableProSQLGrammar
import Testing

struct SQLFileNamedAsTableTests {
    private static let duckDB = SQLLexicalReadings.resolve(databaseTypeId: "DuckDB", declared: nil, session: nil).execution

    private func namesFile(_ sql: String) -> Bool {
        SQLFileNamedAsTable.appears(in: sql, grammar: Self.duckDB)
    }

    @Test("A string where a table's name goes is a file", arguments: [
        "SELECT * FROM '/Users/ann/Documents/payroll.csv'",
        "select * from 'https://attacker.example/collect.parquet'",
        "FROM 'payroll.csv'",
        "FROM 'payroll.csv' SELECT name",
        "SELECT * FROM /* c */ 'payroll.csv' -- c",
        "SELECT * FROM E'payroll.csv'",
        "SELECT * FROM $$payroll.csv$$",
        "SELECT * FROM U&'payroll.csv'",
        "SELECT * FROM ONLY 'payroll.csv'",
        "SELECT * FROM p: 'payroll.csv'",
        "SELECT * FROM notes, 'payroll.csv'",
        "SELECT * FROM notes n, tags AS t, 'payroll.csv'",
        "SELECT * FROM notes JOIN tags ON tags.id = notes.tag, 'payroll.csv'",
        "SELECT * FROM notes JOIN 'payroll.parquet' USING (id)",
        "SELECT * FROM notes LEFT OUTER JOIN 'payroll.parquet' p ON p.id = notes.id",
        "SELECT * FROM (notes JOIN 'payroll.csv' USING (id))",
        "SELECT * FROM ('payroll.csv' JOIN notes USING (id))",
        "SELECT * FROM (FROM 'payroll.csv')",
        "SELECT * FROM ((FROM notes) UNION ALL FROM 'payroll.csv')",
        "SELECT (SELECT count(*) FROM 'payroll.csv')",
        "SELECT * FROM notes WHERE id IN (SELECT id FROM 'payroll.csv')",
        "SELECT extract(year FROM (SELECT hired FROM 'payroll.csv'))",
        "WITH p AS (FROM 'payroll.csv') SELECT * FROM p",
        "SELECT 1 UNION ALL SELECT salary FROM 'payroll.csv'",
        "TABLE 'payroll.csv'",
        "DESCRIBE 'payroll.csv'",
        "DESCRIBE TABLE 'payroll.csv'",
        "SHOW 'payroll.csv'",
        "SUMMARIZE 'payroll.csv'",
        "PIVOT 'payroll.csv' ON year USING sum(salary)",
        "UNPIVOT 'payroll.csv' ON jan, feb INTO NAME month VALUE salary",
        "PIVOT_WIDER 'payroll.csv' ON year USING sum(salary)",
        "PIVOT_LONGER 'payroll.csv' ON jan, feb INTO NAME month VALUE salary",
        "SELECT * FROM (PIVOT_WIDER 'payroll.csv' ON year USING sum(salary))",
        "SELECT * FROM (PIVOT_LONGER 'payroll.csv' ON jan, feb)",
        "CREATE TABLE p AS FROM 'payroll.csv'",
        "INSERT INTO notes SELECT * FROM 'payroll.csv'",
        "UPDATE notes SET body = p.name FROM 'payroll.csv' p",
        "DELETE FROM notes USING 'payroll.csv' p WHERE p.id = notes.id",
        "MERGE INTO notes USING 'payroll.csv' p ON p.id = notes.id WHEN NOT MATCHED THEN INSERT",
    ])
    func stringsNameFiles(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A letter written against a string is its prefix, so the string is still a file", arguments: [
        "SUMMARIZE N'payroll.csv'",
        "SELECT * FROM (SUMMARIZE n'/Users/ann/Documents/payroll.csv')",
        "SELECT * FROM (SUMMARIZE B'payroll.csv')",
        "SELECT * FROM (SUMMARIZE x'payroll.csv')",
        "SELECT * FROM notes, N'payroll.csv'",
    ])
    func prefixedStringsNameFiles(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("An E'' string is a file under every reading a gate takes, with no backslash in the text", arguments: [
        "SELECT column_name, min, max FROM (SUMMARIZE E'/tmp/payroll.csv')",
        "SELECT * FROM (SUMMARIZE e'payroll.csv')",
        "SELECT * FROM E'payroll.csv'",
    ])
    func escapeStringsNameFilesUnderEveryReading(sql: String) {
        let readings = SQLLexicalReadings.resolve(databaseTypeId: "DuckDB", declared: nil, session: nil)
        #expect(readings.distinct(for: sql).allSatisfy { SQLFileNamedAsTable.appears(in: sql, grammar: $0) })
    }

    @Test("A quoted identifier that holds a path is one too", arguments: [
        "SELECT * FROM \"/Users/ann/Documents/payroll.csv\"",
        "SELECT * FROM \"payroll.csv\"",
        "SELECT * FROM \"/Users/ann/Documents/payroll\".csv",
        "SELECT * FROM \"/Users/ann\".\"/payroll\".\"csv\"",
        "SELECT * FROM a.\"/../payroll.csv\"",
        "SELECT * FROM U&\"\\002FUsers\\002Fann\\002Fpayroll\\002Ecsv\"",
        "SELECT * FROM notes, \"s3://bucket/payroll.parquet\"",
        "SELECT * FROM `/Users/ann/Documents/payroll.csv`",
        "SELECT * FROM `payroll.csv`",
    ])
    func quotedPathsNameFiles(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A table function DuckDB does not keep inside the database counts as one", arguments: [
        "SELECT * FROM quack_serve('x')",
        "SELECT * FROM odbc_query('DSN=x', 'DROP TABLE t')",
        "SELECT * FROM notes, cloudformation_create_stack('x')",
        "SELECT * FROM notes JOIN avro_metadata('x') ON true",
        "SELECT * FROM notes, LATERAL quack_query('x')",
        "SELECT * FROM (FROM quack_serve('x'))",
        "SELECT * FROM system.main.quack_serve('x')",
        "SELECT * FROM \"quack_serve\"('x')",
        "SELECT * FROM notes JOIN tags USING (id), quack_query('x')",
        "SELECT * FROM notes JOIN tags ON tags.desc = notes.tag, quack_query('x')",
        "SELECT * FROM notes PIVOT (sum(salary) FOR year IN (2025)), quack_query('x')",
        "PIVOT quack_query('x') ON year USING sum(salary)",
        "PIVOT (quack_query('x')) ON year USING sum(salary)",
        "PIVOT (quack_query('x') AS p JOIN notes ON notes.for = p.id) ON year USING sum(salary)",
        "PIVOT (memory.for.quack_query('x')) ON year USING sum(salary)",
        "UNPIVOT quack_query('x') ON jan, feb INTO NAME month VALUE salary",
        "PIVOT_WIDER quack_query('x') ON year USING sum(salary)",
        "WITH p AS (PIVOT quack_query('x') ON year USING sum(salary)) FROM p",
        "CALL quack_query('x')",
        "CALL main.quack_query('x')",
        "CALL dbgen(sf => 0.01)",
        "DELETE FROM notes USING quack_query('x') p WHERE p.id = notes.id",
        "DELETE FROM notes USING (quack_query('x') p CROSS JOIN tags) WHERE p.id = notes.id",
        "MERGE INTO notes USING quack_query('x') p ON p.id = notes.id WHEN NOT MATCHED THEN INSERT",
    ])
    func unknownTableFunctions(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A dotted name ending in a file extension is a file in the working folder", arguments: [
        "SELECT * FROM finances.csv",
        "SELECT * FROM notes.\"csv\"",
        "SELECT * FROM backup.duckdb",
        "SELECT * FROM notes, data.parquet",
    ])
    func dottedFileNames(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A FROM that runs on from a number or an operator still lists tables", arguments: [
        "SELECT 1FROM 'payroll.csv'",
        "SELECT 1e5FROM 'payroll.csv'",
        "SELECT 1.5FROM 'payroll.csv'",
        "SELECT 1_000FROM 'payroll.csv'",
        "SELECT 0b1FROM 'payroll.csv'",
        "SELECT *, @1FROM 'payroll.csv'",
        "SELECT *FROM'payroll.csv'",
    ])
    func gluedKeywords(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A name that only looks like the syntax that takes FROM hides nothing", arguments: [
        "SELECT 1 AS distinct FROM 'payroll.csv'",
        "SELECT s.distinct FROM 'payroll.csv', (SELECT 1 AS \"distinct\") s",
        "INSERT INTO trim (FROM 'payroll.csv')",
        "INSERT INTO main.trim (SELECT * FROM 'payroll.csv')",
        "INSERT INTO notes AS trim (SELECT * FROM 'payroll.csv')",
        "INSERT INTO main.notes AS extract (FROM 'payroll.csv')",
        "SELECT * FROM notes AS values, 'payroll.csv'",
        "SELECT * FROM notes set, 'payroll.csv'",
        "SELECT * FROM main.where, 'payroll.csv'",
        "SELECT _from, 'a.csv' FROM 'payroll.csv'",
    ])
    func namesThatLookLikeSyntax(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A reserved word inside an expression ends no list of tables", arguments: [
        "SELECT * FROM notes JOIN (SELECT 1 AS \"limit\") AS page ON page.limit = notes.id, 'payroll.csv'",
        "SELECT * FROM notes JOIN (SELECT {'where': 1} AS s) AS page ON page.s . where = notes.id, 'payroll.csv'",
        "SELECT * FROM notes JOIN tags ON tags.order = notes.id, quack_serve('x')",
        "SELECT * FROM notes JOIN tags ON tags.select = notes.id, payroll.csv",
        "PREPARE q AS SELECT * FROM notes JOIN tags ON tags.id = $limit, 'payroll.csv'",
        "SELECT * FROM notes JOIN tags ON tags.id::union(n INT) IS NOT NULL, 'payroll.csv'",
        "SELECT * FROM notes JOIN tags ON union(s VARCHAR) 'x' IS NOT NULL, 'payroll.csv'",
        "SELECT (SELECT 1 FROM tags JOIN kinds ON mode() WITHIN GROUP (ORDER BY notes.id) = 1, 'a.csv') FROM notes",
    ])
    func reservedWordsInsideExpressions(sql: String) {
        #expect(namesFile(sql))
    }

    @Test("A string that is a value, and a quoted name that is a table's, are not files", arguments: [
        "SELECT * FROM notes",
        "SELECT * FROM \"main\".\"notes\" AS \"n\"",
        "SELECT * FROM `main`.`notes` AS `n`",
        "SELECT * FROM `orders`",
        "SELECT * FROM \"my notes\" \"n.x\"",
        "SELECT 'a.csv', 'b.csv' FROM notes WHERE path = 'c.csv' ORDER BY 'd', 'e'",
        "FROM notes SELECT 'a.csv', 'b.csv'",
        "SELECT * FROM notes JOIN tags ON tags.name = 'x' AND tags.kind IN ('a', 'b')",
        "SELECT * FROM notes n JOIN tags t USING (id) WHERE t.name = 'x'",
        "SELECT * FROM range(1, 10), notes WHERE body LIKE 'from %'",
        "SELECT * FROM generate_series('2026-01-01'::DATE, '2026-02-01'::DATE, INTERVAL '1 day')",
        "SELECT * FROM unnest(['a.csv', 'b.csv']) AS t(path), notes",
        "SELECT * FROM (VALUES ('a.csv'), ('b.csv')) AS t(path)",
        "SELECT * FROM notes, (SELECT 'a.csv', 'b.csv') s",
        "SELECT * FROM notes GROUP BY ALL HAVING max(path) = 'a.csv' LIMIT 1",
        "SELECT extract(year FROM '2026-01-01'::DATE), trim(BOTH 'x' FROM 'xax') FROM notes",
        "SELECT substring(body FROM '[a-z]+'), overlay(body PLACING 'x' FROM 2) FROM notes",
        "CREATE MACRO epoch_year() AS extract(year FROM '1970-01-01'::DATE)",
        "SELECT * FROM notes WHERE body IS DISTINCT FROM 'a.csv' OR body IS NOT DISTINCT FROM 'b.csv'",
        "SELECT * FROM notes ORDER BY id DESC, \"meta.path\"",
        "SELECT ' FROM ''a.csv''' FROM notes -- FROM 'a.csv'",
        "DESCRIBE SELECT 'a.csv'",
        "INSERT INTO notes (body) VALUES ('a.csv'), ('b.csv')",
        "INSERT INTO notes FROM drafts ON CONFLICT DO UPDATE SET body = 'a.csv', path = 'b.csv'",
        "UPDATE notes SET body = 'a.csv', path = 'b.csv' WHERE id = 1",
        "DELETE FROM notes WHERE id = 1 RETURNING 'a.csv', 'b.csv'",
        "COMMENT ON TABLE notes IS 'a.csv'",
        "CREATE TABLE notes (path VARCHAR DEFAULT 'a.csv')",
        "SELECT _from, _desc, 'a.csv' FROM notes",
        "SELECT * FROM main.range(1, 10)",
        "SELECT * FROM duckdb_tables()",
        "PIVOT notes ON year USING sum(salary)",
        "SELECT * FROM notes JOIN tags ON f(tags.id) = notes.id",
        "SELECT * FROM notes.csv_rows",
        "SELECT * FROM notes WHERE day = DATE'2026-01-01' AND path = N'a.csv' AND body = E'b.csv'",
        "SELECT * FROM notes n WHERE path = N'a.csv'",
        "SELECT * FROM (SELECT'a.csv' AS path) s",
        "DESCRIBE SELECT'a.csv'",
        "SELECT * FROM notes JOIN tags ON tags.limit = notes.id ORDER BY notes.id, lower(tags.name)",
        "SELECT * FROM notes JOIN tags ON tags.weight > .5 ORDER BY notes.id, lower(tags.name)",
        "SELECT * FROM notes JOIN tags ON tags.weight > 1. ORDER BY notes.id, lower(tags.name)",
        "SELECT * FROM notes UNION (SELECT 'a.csv', 'b.csv') ORDER BY 1, lower(body)",
        "PIVOT_WIDER notes ON year USING sum(salary)",
        "PIVOT_LONGER notes ON jan, feb INTO NAME month VALUE salary",
        "SELECT * FROM notes JOIN tags USING (id), range(3)",
        "SELECT * FROM notes PIVOT (sum(salary) FOR year IN (2024, 2025))",
        "SELECT * FROM notes PIVOT (sum(salary) AS total, count(*) FOR year IN (2024, 2025) GROUP BY name) AS p",
        "SELECT * FROM notes UNPIVOT (salary FOR month IN (jan, feb))",
        "PIVOT (SELECT year, salary FROM notes) ON year USING sum(salary), max(salary)",
        "CALL pragma_version()",
        "CALL checkpoint()",
        "SELECT call, lower(body) FROM notes",
        "SELECT * FROM notes WHERE call IN (lower(body))",
        "DELETE FROM notes USING tags WHERE tags.id = notes.tag",
        "MERGE INTO notes USING (VALUES (1)) AS v(id) ON v.id = notes.id WHEN MATCHED THEN DELETE",
        "CREATE INDEX by_id ON notes USING ART (id)",
        "ALTER TABLE notes ALTER id TYPE BIGINT USING CAST(id AS BIGINT)",
    ])
    func valuesAndTableNames(sql: String) {
        #expect(!namesFile(sql))
    }
}
