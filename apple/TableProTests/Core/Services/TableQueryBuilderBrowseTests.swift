import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private final class BrowseRecordingDriver: PluginDriverStub, @unchecked Sendable {
    var receivedBrowse: UUID?
    var schemaCalls = 0

    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}

    func buildBrowseQuery(
        table: String,
        schema: String?,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        schemaCalls += 1
        return "page"
    }

    func buildBrowseQuery(
        table: String,
        schema: String?,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int,
        browse: UUID
    ) -> String? {
        receivedBrowse = browse
        return "page of \(browse.uuidString)"
    }
}

private final class PlainBrowseDriver: PluginDriverStub, @unchecked Sendable {
    var supportsSchemas: Bool { false }
    var supportsTransactions: Bool { false }
    var currentSchema: String? { nil }
    var serverVersion: String? { nil }

    func ping() async throws {}

    func buildBrowseQuery(
        table: String,
        sortColumns: [(columnIndex: Int, ascending: Bool)],
        columns: [String],
        limit: Int,
        offset: Int
    ) -> String? {
        "\(table) \(limit) \(offset)"
    }
}

struct TableQueryBuilderBrowseTests {
    private static func builder(_ driver: any PluginDatabaseDriver) -> TableQueryBuilder {
        TableQueryBuilder(databaseType: .mongodb, pluginDriver: driver, pagination: .offset, dialectQuote: SQLEscaping.quoteIdentifier)
    }

    @Test("A tab's page names the tab to the driver, every page alike")
    func pageNamesItsTab() {
        let driver = BrowseRecordingDriver()
        let tab = UUID()
        let first = Self.builder(driver).buildBaseQuery(tableName: "orders", limit: 50, offset: 0, browse: tab)
        let second = Self.builder(driver).buildBaseQuery(tableName: "orders", limit: 50, offset: 50, browse: tab)
        #expect(first == "page of \(tab.uuidString)")
        #expect(second == first)
        #expect(driver.receivedBrowse == tab)
        #expect(driver.schemaCalls == 0)
    }

    @Test("A page with no tab, as an MCP read builds it, asks the driver without one")
    func pageWithoutATab() {
        let driver = BrowseRecordingDriver()
        #expect(Self.builder(driver).buildBaseQuery(tableName: "orders", limit: 50, offset: 0) == "page")
        #expect(driver.receivedBrowse == nil)
        #expect(driver.schemaCalls == 1)
    }

    @Test("A driver that knows nothing of tabs answers a tab's page as it answers any other")
    func driverWithoutTabs() {
        let query = Self.builder(PlainBrowseDriver()).buildBaseQuery(tableName: "orders", limit: 50, offset: 100, browse: UUID())
        #expect(query == "orders 50 100")
    }
}
