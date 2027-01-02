//
//  CompareSyncEngineFamily.swift
//  TablePro
//
//  Which pairs of database types may generate a structure sync script.
//  Column data types are driver-native strings, so generating DDL for one engine
//  from another engine's metadata is unsound. Comparison stays available across
//  engines as an informational read; only script generation is gated.
//

import Foundation
import TableProPluginKit

internal enum CompareSyncEngineFamily {
    /// A sampled column list is not a schema. A field the source's sample missed reads as one the
    /// target holds and the source does not, and a script would remove it from every document of
    /// the target.
    internal static func canGenerateStructureScript(
        from source: DatabaseType,
        to target: DatabaseType,
        sourceSession: PluginSessionLexicalState? = nil,
        targetSession: PluginSessionLexicalState? = nil
    ) -> Bool {
        guard !source.columnsAreSampled, !target.columnsAreSampled else { return false }
        let sourceFamily = SQLTypeFamily.of(source, session: sourceSession)
        guard sourceFamily == SQLTypeFamily.of(target, session: targetSession) else { return false }
        guard source != target else { return true }
        return sameFamily(source, target)
    }

    internal static func sameFamily(_ lhs: DatabaseType, _ rhs: DatabaseType) -> Bool {
        guard lhs != rhs else { return true }
        let key = [lhs.rawValue, rhs.rawValue].sorted().joined(separator: "\u{1F}")
        return compatiblePairKeys.contains(key)
    }

    private static let compatiblePairKeys: Set<String> = {
        let pairs: [[DatabaseType]] = [
            [.mysql, .mariadb],
            [.postgresql, .kingbasees]
        ]
        return Set(pairs.map { $0.map { $0.rawValue }.sorted().joined(separator: "\u{1F}") })
    }()

    internal static func structureScriptRefusal(
        from source: DatabaseType,
        to target: DatabaseType,
        sourceSession: PluginSessionLexicalState? = nil,
        targetSession: PluginSessionLexicalState? = nil
    ) -> String {
        if let sampled = [source, target].first(where: \.columnsAreSampled) {
            return String(
                format: String(localized: "%@ lists a collection's fields from a sample of its documents, so structures can be compared but no script is generated."),
                sampled.rawValue
            )
        }
        if let moded = [(source, sourceSession), (target, targetSession)]
            .first(where: { SQLTypeFamily.leavesFamily($0.0, session: $0.1) }) {
            return String(
                format: String(localized: "%@ runs in a compatibility mode with column types of its own, so structures can be compared but no script is generated."),
                moded.0.rawValue
            )
        }
        return String(
            format: String(localized: "Structure sync needs matching database types. %@ and %@ can be compared, but no script is generated."),
            source.rawValue, target.rawValue
        )
    }

    internal enum KeyOrderStorage: Equatable {
        case stored
        case ignored
        case unknown
    }

    // MySQL before 8.0 and MariaDB before 10.8 read `DESC` in an index and keep the key ascending. Another server that
    // speaks their protocol, or one that doesn't say its version, isn't known to do either.
    internal static func keyOrderStorage(_ type: DatabaseType, serverVersion: String?) -> KeyOrderStorage {
        guard speaksMySQL(type) else { return .stored }
        guard let release = mysqlRelease(type, serverVersion: serverVersion) else { return .unknown }
        return release.version < (release.isMariaDB ? (10, 8) : (8, 0)) ? .ignored : .stored
    }

    // MySQL hides an index from 8.0 and MariaDB from 10.6. Another server that speaks their protocol isn't known to.
    internal static func hidesIndexes(_ type: DatabaseType, serverVersion: String?) -> Bool {
        guard speaksMySQL(type) else { return true }
        guard let release = mysqlRelease(type, serverVersion: serverVersion) else { return false }
        return release.version >= (release.isMariaDB ? (10, 6) : (8, 0))
    }

    internal struct IndexStorage: Equatable {
        internal let keyOrder: KeyOrderStorage
        internal let hidesIndexes: Bool
    }

    internal static func indexStorage(_ type: DatabaseType, serverVersion: String?) -> IndexStorage {
        IndexStorage(
            keyOrder: keyOrderStorage(type, serverVersion: serverVersion),
            hidesIndexes: hidesIndexes(type, serverVersion: serverVersion)
        )
    }

    private static func speaksMySQL(_ type: DatabaseType) -> Bool {
        [.mysql, .mariadb, .tidb, .oceanbase, .databend, .starrocks].contains(type)
    }

    // Nil for another server behind either's protocol, and for one that doesn't say its version.
    private static func mysqlRelease(
        _ type: DatabaseType,
        serverVersion: String?
    ) -> (isMariaDB: Bool, version: (Int, Int))? {
        guard type == .mysql || type == .mariadb, var version = serverVersion?.lowercased() else { return nil }
        let others = ["tidb", "oceanbase", "databend", "starrocks", "doris", "maxscale", "proxysql", "vitess"]
        guard !others.contains(where: version.contains) else { return nil }
        if version.hasPrefix("5.5.5-") { version.removeFirst(6) }
        let release = version.prefix { $0.isNumber || $0 == "." }.split(separator: ".").compactMap { Int($0) }
        guard let major = release.first, let minor = release[safe: 1] else { return nil }
        return (version.contains("mariadb"), (major, minor))
    }

    internal static func comparesKeyOrder(_ source: KeyOrderStorage, _ target: KeyOrderStorage) -> Bool {
        source == .stored && target == .stored
    }

    internal static func crossEngineDataWarning(from source: DatabaseType, to target: DatabaseType) -> String? {
        guard source != target else { return nil }
        return String(
            format: String(localized: "Syncing data from %@ to %@. Value formatting can differ between engines; review the script before applying."),
            source.rawValue, target.rawValue
        )
    }
}
