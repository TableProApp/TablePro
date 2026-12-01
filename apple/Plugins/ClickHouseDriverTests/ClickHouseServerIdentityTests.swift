import Foundation
import TableProPluginKit
import Testing

struct ClickHouseServerIdentityTests {
    @Test("A release reads as ClickHouse and its four numbers")
    func plainRelease() {
        #expect(ClickHousePluginDriver.identity(versionText: "24.3.1.2672") == PluginServerIdentity(
            product: "ClickHouse", version: "24.3.1.2672"
        ))
    }

    @Test("A vendor build keeps its name in the report, not the version")
    func vendorBuild() {
        #expect(ClickHousePluginDriver.identity(versionText: "23.8.11.29.altinitystable") == PluginServerIdentity(
            product: "ClickHouse", version: "23.8.11.29", report: "23.8.11.29.altinitystable"
        ))
    }

    @Test("A version() that is not a number names the product alone, with what it said")
    func unreadableRelease() {
        #expect(ClickHousePluginDriver.identity(versionText: "unknown") == PluginServerIdentity(
            product: "ClickHouse", report: "unknown"
        ))
    }
}
