import Foundation
import Testing

struct SQLExportDefinitionScopeTests {
    @Test("Each of a table's names under the source's database loses it, and every other name and literal stays")
    func tableNames() {
        let snowflake = """
            create or replace TABLE SHOP."Sales".ORDERS cluster by (ID)(
            \tID NUMBER(38,0) NOT NULL DEFAULT SHOP."Sales".SEQ.NEXTVAL COMMENT 'it''s SHOP.A.B \\' SHOP.A.B',
            \tforeign key (ID) references SHOP.PUBLIC.PARENT(ID), -- SHOP.A.B
            \tforeign key (ID) references OTHER.PUBLIC.PARENT(ID)
            );
            """
        let expected = """
            create or replace TABLE "Sales".ORDERS cluster by (ID)(
            \tID NUMBER(38,0) NOT NULL DEFAULT "Sales".SEQ.NEXTVAL COMMENT 'it''s SHOP.A.B \\' SHOP.A.B',
            \tforeign key (ID) references PUBLIC.PARENT(ID), -- SHOP.A.B
            \tforeign key (ID) references OTHER.PUBLIC.PARENT(ID)
            );
            """
        #expect(SQLExportDefinitionScope.droppingDatabase(from: snowflake, lexis: .snowflake, inBody: true) == expected)
    }

    @Test("A BigQuery path quoted whole keeps its dataset and name, whatever dots the project holds")
    func googleSQLNames() {
        let stored = """
            CREATE TABLE `example.com:shop.sales.orders`
            (
              id INT64 OPTIONS(description="a \\" `example.com:shop.sales.x` # b"), # `example.com:shop.sales.y`
              FOREIGN KEY (id) REFERENCES `example.com:shop`.sales.parent(id) NOT ENFORCED
            );
            """
        let expected = """
            CREATE TABLE `sales.orders`
            (
              id INT64 OPTIONS(description="a \\" `example.com:shop.sales.x` # b"), # `example.com:shop.sales.y`
              FOREIGN KEY (id) REFERENCES `sales.parent`(id) NOT ENFORCED
            );
            """
        #expect(SQLExportDefinitionScope.droppingDatabase(from: stored, lexis: .googleSQL, inBody: true) == expected)
    }

    @Test("A view or routine loses the database in its header alone")
    func headerOnly() {
        let view = "CREATE VIEW lake.sales.recent SECURITY DEFINER AS SELECT * FROM lake.sales.orders"
        #expect(SQLExportDefinitionScope.droppingDatabase(from: view, lexis: .standard, inBody: false)
            == "CREATE VIEW sales.recent SECURITY DEFINER AS SELECT * FROM lake.sales.orders")
        let routine = "CREATE OR REPLACE FUNCTION \"SHOP\".\"Sales\".\"a.b\"(\"X\" NUMBER) RETURNS NUMBER AS $$ SHOP.A.B $$"
        #expect(SQLExportDefinitionScope.droppingDatabase(from: routine, lexis: .snowflake, inBody: false)
            == "CREATE OR REPLACE FUNCTION \"Sales\".\"a.b\"(\"X\" NUMBER) RETURNS NUMBER AS $$ SHOP.A.B $$")
    }

    @Test("A header that names no database is left as it is", arguments: [
        "CREATE VIEW sales.recent AS SELECT * FROM lake.sales.orders",
        "create or replace view RECENT as select a.b.c from t",
        "CREATE TABLE \"a.b.c\" (id bigint)",
        "SELECT lake.sales.orders",
        "CREATE TABLE \"lake.sales",
        "",
    ])
    func unqualifiedHeader(definition: String) {
        #expect(SQLExportDefinitionScope.droppingDatabase(from: definition, lexis: .standard, inBody: false) == definition)
    }

    @Test("A bare name takes the schema where DuckDB's grammar allows one", arguments: [
        ("CREATE OR REPLACE TEMP VIEW IF NOT EXISTS v(a) AS SELECT 1;", "CREATE OR REPLACE TEMP VIEW IF NOT EXISTS \"main\".v(a) AS SELECT 1;"),
        ("CREATE TABLE \"if\"(\"references\" INTEGER, s VARCHAR DEFAULT(' REFERENCES t('));",
         "CREATE TABLE \"main\".\"if\"(\"references\" INTEGER, s VARCHAR DEFAULT(' REFERENCES t('));"),
        ("CREATE INDEX i ON t USING HNSW (v);", "CREATE INDEX i ON \"main\".t USING HNSW (v);"),
        ("CREATE INDEX i ON \"main\".t(v);", "CREATE INDEX i ON \"main\".t(v);"),
        ("CREATE OR REPLACE MACRO \"main\".\"m\"(x) AS x;", "CREATE OR REPLACE MACRO \"main\".\"m\"(x) AS x;"),
    ])
    func qualifies(definition: String, expected: String) {
        #expect(SQLExportDefinitionScope.qualifying(definition, with: "\"main\"", inBody: true) == expected)
    }
}
