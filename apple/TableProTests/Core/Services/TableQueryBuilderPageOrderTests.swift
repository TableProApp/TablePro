import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

// SQL Server's and Oracle's drivers are handed the sort as positions and write the page themselves.
private final class PageWritingDriver: PluginDriverStub, @unchecked Sendable {
    func buildBrowseQuery(
        table: String, schema: String?, sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String],
        limit: Int, offset: Int
    ) -> String? {
        order(sortColumns, columns)
    }

    func buildFilteredQuery(
        table: String, schema: String?, queryFilters: [PluginQueryFilter], logicMode: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)], columns: [String], limit: Int, offset: Int,
        columnKinds: [String: PluginColumnKind]
    ) -> String? {
        order(sortColumns, columns)
    }

    private func order(_ sorts: [(columnIndex: Int, ascending: Bool)], _ columns: [String]) -> String {
        sorts.map { "\(columns[$0.columnIndex]) \($0.ascending ? "ASC" : "DESC")" }.joined(separator: ", ")
    }
}

@MainActor
struct TableQueryBuilderPageOrderTests {
    private let columns = ["id", "status", "note"]
    private let byStatus = SortState(
        columns: [SortColumn(columnIndex: 1, direction: .descending, columnName: "status")], source: .user
    )

    private func builder(
        _ type: DatabaseType, driver: (any PluginDatabaseDriver)? = nil
    ) -> TableQueryBuilder {
        let dialect = PluginManager.shared.sqlDialect(for: type)
        return TableQueryBuilder(
            databaseType: type, pluginDriver: driver, dialect: dialect,
            pagination: PluginManager.shared.paginationCapability(for: type),
            dialectQuote: dialect.map { quoteIdentifierFromDialect($0) } ?? { $0 }
        )
    }

    private func page(_ type: DatabaseType) -> String {
        let builder = builder(type)
        return builder.buildBaseQuery(
            tableName: "orders", sortState: builder.pageOrder(byStatus, primaryKeys: ["id"], columns: columns),
            columns: columns, limit: 100, offset: 200
        )
    }

    @Test("A page the app writes orders ties by the key")
    func appWrittenPages() {
        #expect(page(.mysql) == "SELECT * FROM `orders` ORDER BY `status` DESC, `id` DESC LIMIT 100 OFFSET 200")
        #expect(page(.postgresql) == "SELECT * FROM \"orders\" ORDER BY \"status\" DESC, \"id\" DESC LIMIT 100 OFFSET 200")
        #expect(page(.sqlite) == "SELECT * FROM `orders` ORDER BY `status` DESC, `id` DESC LIMIT 100 OFFSET 200")
        for type in [DatabaseType.mariadb, .redshift, .cockroachdb, .duckdb, .clickhouse, .snowflake] {
            let query = page(type)
            #expect(query.contains("status"), "\(type)")
            #expect(query.contains(/ORDER BY .status. DESC, .id. DESC/), "\(type): \(query)")
        }
    }

    @Test("A driver that writes its own pages is handed the key too, filtered or not, with columns hidden")
    func driverWrittenPages() {
        for type in [DatabaseType.mssql, .oracle, .bigQuery, .spanner] {
            let builder = builder(type, driver: PageWritingDriver())
            let order = builder.pageOrder(byStatus, primaryKeys: ["id"], columns: columns)
            #expect(
                builder.buildBaseQuery(
                    tableName: "orders", sortState: order, columns: columns, selectColumns: ["id", "status"]
                ) == "status DESC, id DESC", "\(type)"
            )
            #expect(
                builder.buildFilteredQuery(
                    tableName: "orders", filters: [TableFilter(columnName: "status", filterOperator: .equal, value: "new")],
                    sortState: order, columns: columns
                ) == "status DESC, id DESC", "\(type)"
            )
        }
    }

    // Qdrant refuses a second sort column, Firestore needs an index for one, and MongoDB's driver adds `_id` itself.
    // DynamoDB runs only a sort by its sort key alone. SurrealDB's driver adds `id` itself.
    @Test("An engine that cannot take a second column, or whose driver breaks ties, keeps the sort as chosen")
    func enginesLeftAlone() {
        for type in [
            DatabaseType.mongodb, .dynamodb, .surrealdb, .qdrant, .firestore,
        ] {
            #expect(builder(type).pageOrder(byStatus, primaryKeys: ["id"], columns: columns) == byStatus, "\(type)")
        }
    }
}
