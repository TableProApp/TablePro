import Foundation
import TableProDuckDBCore
import Testing

@Test func theLockLeavesEverySettingOpenButLoggingAndProfiling() {
    let statements = DuckDBConfigurationLock.statements(
        settingNames: ["threads", "memory_limit", "TimeZone", "enable_logging", "profile_output", "ENABLE_PROFILING",
                       "log_query_path", "lock_configuration", "allowed_configs"]
    )
    #expect(statements == [
        "SET allowed_configs = system.main.list_value('threads', 'memory_limit', 'TimeZone')",
        "SET lock_configuration = true",
    ])
}

@Test func aSettingNameIsWrittenAsAStringLiteral() {
    let statements = DuckDBConfigurationLock.statements(settingNames: ["it's"])
    #expect(statements.first == "SET allowed_configs = system.main.list_value('it''s')")
}

@Test func theShadowingCheckCanBeLimitedToOneCatalog() {
    #expect(!DuckDBBuiltInShadowing.query().contains("f.database_name ="))
    #expect(DuckDBBuiltInShadowing.query(catalog: "o'k").contains("AND f.database_name = 'o''k'"))
}

@Test func aShadowingMacroIsNamedWithItsCatalogAndSchema() {
    let rows: [[String?]] = [["budget", "main", "duckdb_settings"], ["budget", "s2", "count_star"], [nil, "main", "x"]]
    #expect(DuckDBBuiltInShadowing.names(fromRows: rows) == ["budget.main.duckdb_settings", "budget.s2.count_star"])
}

@Test func onlyAFullPathOrTheInMemoryDatabaseOpens() {
    for accepted in ["", ":memory:", "/Users/me/sales.duckdb", "/tmp/postgres:dbname=x.duckdb", "/srv/https://x"] {
        #expect(DuckDBDatabasePath.isFullPathOrInMemory(accepted), "\(accepted)")
    }
    for refused in [
        "postgres:dbname=sales host=db.internal.example hostaddr=203.0.113.7", "md:sales", "sqlite:/Users/me/app.db",
        "https://example.com/sales.duckdb", "s3://bucket/sales.duckdb", "sales.duckdb", ":memory:sales",
        " /Users/me/sales.duckdb", "tablepro_no_such_extension:sales.duckdb",
    ] {
        #expect(!DuckDBDatabasePath.isFullPathOrInMemory(refused), "\(refused)")
    }
}
