import Foundation
import TableProPluginKit
import Testing

// The product comes from what the server said, not the connection type: one plugin answers MySQL, MariaDB and TiDB.
struct MySQLServerIdentityTests {
    private static func identity(banner: String, releaseText: String? = nil) -> PluginServerIdentity {
        MySQLServerFlavor.fromBanner(banner).serverIdentity(banner: banner, releaseText: releaseText)
    }

    @Test("A MySQL banner reads as MySQL and its release, with the build suffix kept as the report")
    func mysqlBanner() {
        #expect(Self.identity(banner: "8.0.35-0ubuntu0.22.04.1") == PluginServerIdentity(
            product: "MySQL", version: "8.0.35", report: "8.0.35-0ubuntu0.22.04.1"
        ))
        #expect(Self.identity(banner: "8.4.3") == PluginServerIdentity(product: "MySQL", version: "8.4.3"))
    }

    @Test("A MariaDB banner names MariaDB, also on a MySQL connection")
    func mariadbBanner() {
        #expect(Self.identity(banner: "10.11.6-MariaDB-0+deb12u1-log") == PluginServerIdentity(
            product: "MariaDB", version: "10.11.6", report: "10.11.6-MariaDB-0+deb12u1-log"
        ))
        #expect(Self.identity(banner: "5.5.5-10.6.16-MariaDB").version == "10.6.16")
    }

    @Test("A TiDB banner names TiDB's own release, not the MySQL number it answers with")
    func tidbBanner() {
        #expect(Self.identity(banner: "8.0.11-TiDB-v7.5.1") == PluginServerIdentity(
            product: "TiDB", version: "7.5.1", report: "8.0.11-TiDB-v7.5.1"
        ))
    }

    @Test("A TiDB whose banner was overridden reads its release from tidb_version()")
    func tidbProbedRelease() {
        let flavor = MySQLServerFlavor.tidb(version: MySQLEngineVersion(major: 8, minor: 5, patch: 1))
        #expect(flavor.serverIdentity(banner: "8.0.36", releaseText: nil).version == "8.5.1")
        #expect(MySQLServerFlavor.tidb(version: nil).serverIdentity(banner: "8.0.36", releaseText: nil).version == nil)
    }

    @Test("Databend names the release after the MySQL one in its banner")
    func databendBanner() {
        let banner = "8.0.90-v1.2.881-ca29960f5c(rust-1.94.0-nightly-2026-04-17T02:30:29.281093406Z)"
        let identity = MySQLServerFlavor.databend.serverIdentity(banner: banner, releaseText: nil)
        #expect(identity == PluginServerIdentity(product: "Databend", version: "1.2.881", report: banner))
    }

    @Test("OceanBase names the four-part release its comment gives, never the 5.7.25 handshake")
    func oceanbaseComment() {
        let comment = "OceanBase_CE 4.2.1.8 (r108000022024072217-499f8a2) (Built Jul 22 2024 17:43:52)"
        let flavor = MySQLServerFlavor.oceanbase(version: MySQLEngineVersion(major: 4, minor: 2, patch: 1))
        #expect(flavor.serverIdentity(banner: "5.7.25", releaseText: comment) == PluginServerIdentity(
            product: "OceanBase", version: "4.2.1.8", report: comment
        ))
        #expect(flavor.serverIdentity(banner: "5.7.25", releaseText: "5.7.25-OceanBase_CE-v4.4.2.1").version == "4.4.2.1")
        #expect(flavor.serverIdentity(banner: "5.7.25", releaseText: nil).version == "4.2.1")
    }

    @Test("StarRocks names current_version(), and no version when it was not read")
    func starrocksRelease() {
        #expect(MySQLServerFlavor.starrocks.serverIdentity(banner: "8.0.33", releaseText: "3.3.5-5f0b3d9") == PluginServerIdentity(
            product: "StarRocks", version: "3.3.5", report: "3.3.5-5f0b3d9"
        ))
        #expect(MySQLServerFlavor.starrocks.serverIdentity(banner: "8.0.33", releaseText: nil) == PluginServerIdentity(
            product: "StarRocks"
        ))
    }

    @Test("The text that named OceanBase is the comment when it parsed, else @@version")
    func oceanbaseReleaseText() {
        #expect(MySQLFlavorResolution.oceanbaseReleaseText(
            versionComment: "OceanBase 4.2.5.4 (r1-abc)", serverVersion: "5.7.25-OceanBase-v4.2.5.4"
        ) == "OceanBase 4.2.5.4 (r1-abc)")
        #expect(MySQLFlavorResolution.oceanbaseReleaseText(
            versionComment: "OceanBase Cloud build", serverVersion: "5.7.25-OceanBase-v4.2.5.4"
        ) == "5.7.25-OceanBase-v4.2.5.4")
    }
}
