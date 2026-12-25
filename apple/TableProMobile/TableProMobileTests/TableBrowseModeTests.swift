import Foundation
@testable import TableProMobile
import TableProModels
import Testing

@Suite("Table browse mode")
struct TableBrowseModeTests {
    @Test("a driver that reads key contents browses keys")
    func keyContentsDriver() {
        #expect(TableBrowseMode(driver: MockKeyContentsDriver(), databaseType: .redis) == .keyContents)
        #expect(TableBrowseMode.keyContentsReader(of: MockKeyContentsDriver()) != nil)
    }

    @Test("the Redis driver browses keys")
    func redisDriver() {
        #expect(TableBrowseMode(driver: RedisDriver(host: "localhost", port: 6_379, password: nil), databaseType: .redis) == .keyContents)
    }

    @Test("a SQL driver browses rows")
    func sqlDriver() {
        #expect(TableBrowseMode(driver: MockDatabaseDriver(), databaseType: .mysql) == .sql)
        #expect(TableBrowseMode.keyContentsReader(of: MockDatabaseDriver()) == nil)
    }

    @Test("a lost session keeps the mode its engine browses in")
    func noDriver() {
        #expect(TableBrowseMode(driver: nil, databaseType: .mysql) == .sql)
        #expect(TableBrowseMode(driver: nil, databaseType: .redis) == .keyContents)
    }
}
