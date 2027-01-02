import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct CompareSyncSessionFamilyTests {
    private static let oracleMode = PluginSessionLexicalState(determined: [.plsqlBlocks], enabled: [.plsqlBlocks])
    private static let pgMode = PluginSessionLexicalState(determined: [.plsqlBlocks], enabled: [])

    @Test
    func kingbaseESSyncsStructureWithPostgreSQLInPostgreSQLMode() {
        #expect(CompareSyncEngineFamily.canGenerateStructureScript(
            from: .postgresql, to: .kingbasees, sourceSession: nil, targetSession: Self.pgMode
        ))
        #expect(CompareSyncEngineFamily.canGenerateStructureScript(
            from: .kingbasees, to: .postgresql, sourceSession: Self.pgMode, targetSession: nil
        ))
    }

    @Test
    func anOracleModeServerSyncsStructureOnlyWithAnotherOne() {
        #expect(!CompareSyncEngineFamily.canGenerateStructureScript(
            from: .postgresql, to: .kingbasees, sourceSession: nil, targetSession: Self.oracleMode
        ))
        #expect(!CompareSyncEngineFamily.canGenerateStructureScript(
            from: .kingbasees, to: .kingbasees, sourceSession: Self.pgMode, targetSession: Self.oracleMode
        ))
        #expect(CompareSyncEngineFamily.canGenerateStructureScript(
            from: .kingbasees, to: .kingbasees, sourceSession: Self.oracleMode, targetSession: Self.oracleMode
        ))
        let refusal = CompareSyncEngineFamily.structureScriptRefusal(
            from: .postgresql, to: .kingbasees, sourceSession: nil, targetSession: Self.oracleMode
        )
        #expect(refusal.contains("compatibility mode"))
    }

    @Test("A server that reads DESC and doesn't store it is known by its version", arguments: [
        ("5.7.44-log", .ignored), ("5.6.51", .ignored), ("8.0.36", .stored), ("8.4.13", .stored), ("9.1.0", .stored),
        ("10.6.28-MariaDB-ubu2204", .ignored), ("5.5.5-10.3.39-MariaDB", .ignored), ("10.8.1-MariaDB", .stored),
        ("11.4.14-MariaDB-ubu2404", .stored), ("5.5.5-10.11.6-MariaDB", .stored),
        ("5.7.25-TiDB-v7.5.1", .unknown), ("5.7.44-ProxySQL", .unknown), ("", .unknown), (nil, .unknown)
    ] as [(String?, CompareSyncEngineFamily.KeyOrderStorage)])
    func olderServersKeepNoKeyOrder(version: String?, storage: CompareSyncEngineFamily.KeyOrderStorage) {
        #expect(CompareSyncEngineFamily.keyOrderStorage(.mysql, serverVersion: version) == storage)
        #expect(CompareSyncEngineFamily.keyOrderStorage(.mariadb, serverVersion: version) == storage)
        #expect(CompareSyncEngineFamily.keyOrderStorage(.postgresql, serverVersion: version) == .stored)
        #expect(CompareSyncEngineFamily.keyOrderStorage(.tidb, serverVersion: version) == .unknown)
    }

    @Test("A server that hides an index from its optimizer is known by its version", arguments: [
        ("5.7.44-log", false), ("8.0.36", true), ("9.1.0", true), ("10.5.28-MariaDB", false),
        ("5.5.5-10.6.28-MariaDB", true), ("11.4.14-MariaDB-ubu2404", true), ("8.0.11-TiDB-v8.5.0", false), (nil, false)
    ] as [(String?, Bool)])
    func olderServersHideNoIndex(version: String?, hides: Bool) {
        #expect(CompareSyncEngineFamily.hidesIndexes(.mysql, serverVersion: version) == hides)
        #expect(CompareSyncEngineFamily.hidesIndexes(.mariadb, serverVersion: version) == hides)
        #expect(!CompareSyncEngineFamily.hidesIndexes(.tidb, serverVersion: version))
        #expect(CompareSyncEngineFamily.hidesIndexes(.postgresql, serverVersion: version))
    }

    @Test("The order is compared only where both servers are known to store it")
    func bothSidesMustStoreTheOrder() {
        #expect(CompareSyncEngineFamily.comparesKeyOrder(.stored, .stored))
        for other in [CompareSyncEngineFamily.KeyOrderStorage.ignored, .unknown] {
            #expect(!CompareSyncEngineFamily.comparesKeyOrder(other, .stored))
            #expect(!CompareSyncEngineFamily.comparesKeyOrder(.stored, other))
        }
    }

    @Test("Two notices share one bar, under the first one's title")
    func noticesAreJoined() {
        let script = CompareNotice(severity: .warning, title: "Review", detail: "a")
        let order = CompareNotice(title: "Order", detail: "b")
        #expect(CompareNotice.joined(script, order) == CompareNotice(severity: .warning, title: "Review", detail: "a\nb"))
        #expect(CompareNotice.joined(nil, order) == order)
        #expect(CompareNotice.joined(script, nil) == script)
        #expect(CompareNotice.joined(nil, nil) == nil)
    }

    @Test
    func postgreSQLStaysUnpairedWithItsOtherVariants() {
        #expect(!CompareSyncEngineFamily.canGenerateStructureScript(from: .postgresql, to: .cockroachdb))
        #expect(!CompareSyncEngineFamily.canGenerateStructureScript(from: .postgresql, to: .pglite))
    }
}
