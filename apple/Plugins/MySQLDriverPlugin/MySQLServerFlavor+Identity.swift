import Foundation
import TableProMySQLCore
import TableProPluginKit

extension MySQLServerFlavor {
    // `releaseText` is what a fork said of itself at connect when its handshake carries a MySQL number instead:
    // StarRocks' `current_version()`, OceanBase's `@@version_comment` or `@@version`.
    func serverIdentity(banner: String, releaseText: String?) -> PluginServerIdentity {
        switch self {
        case .mysql:
            return Self.identity("MySQL", version: MySQLServerRelease.version(fromBanner: banner), reported: banner)
        case .mariadb:
            return Self.identity("MariaDB", version: MySQLServerRelease.version(fromBanner: banner), reported: banner)
        case .tidb(let version):
            let release = Self.tidbRelease(fromBanner: banner) ?? version.flatMap(\.releaseText)
            return Self.identity("TiDB", version: release, reported: banner)
        case .databend:
            return Self.identity("Databend", version: MySQLServerRelease.databendVersion(fromBanner: banner), reported: banner)
        case .oceanbase(let version):
            let release = releaseText.flatMap { text in
                Self.oceanbaseRelease(fromVersionComment: text) ?? Self.oceanbaseRelease(fromServerVersion: text)
            } ?? version.flatMap(\.releaseText)
            return Self.identity("OceanBase", version: release, reported: releaseText ?? banner)
        case .starrocks:
            let release = releaseText.flatMap { MySQLServerRelease.release(in: Substring($0)) }
            return Self.identity("StarRocks", version: release, reported: releaseText)
        }
    }

    // "8.0.11-TiDB-v7.5.1" is TiDB 7.5.1.
    static func tidbRelease(fromBanner banner: String) -> String? {
        guard let marker = banner.range(of: "-TiDB-v", options: .caseInsensitive) else { return nil }
        return MySQLServerRelease.release(in: banner[marker.upperBound...])
    }

    private static func identity(_ product: String, version: String?, reported: String?) -> PluginServerIdentity {
        PluginServerIdentity(product: product, version: version, report: reported == version ? nil : reported)
    }
}

extension MySQLEngineVersion {
    // A banner that named TiDB with no readable number parses as 0.0.0, which is no release.
    var releaseText: String? {
        major == 0 && minor == 0 && patch == 0 ? nil : "\(major).\(minor).\(patch)"
    }
}
