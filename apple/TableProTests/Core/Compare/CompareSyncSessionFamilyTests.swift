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
        ("5.7.44-log", true), ("5.6.51", true), ("8.0.36", false), ("8.4.13", false), ("9.1.0", false),
        ("10.6.28-MariaDB-ubu2204", true), ("5.5.5-10.3.39-MariaDB", true), ("10.8.1-MariaDB", false),
        ("11.4.14-MariaDB-ubu2404", false), ("5.5.5-10.11.6-MariaDB", false),
        ("5.7.25-TiDB-v7.5.1", false), ("5.7.44-ProxySQL", false), ("", false), (nil, false)
    ] as [(String?, Bool)])
    func olderServersKeepNoKeyOrder(version: String?, ignores: Bool) {
        #expect(CompareSyncEngineFamily.ignoresKeyOrder(.mysql, serverVersion: version) == ignores)
        #expect(CompareSyncEngineFamily.ignoresKeyOrder(.mariadb, serverVersion: version) == ignores)
        #expect(!CompareSyncEngineFamily.ignoresKeyOrder(.postgresql, serverVersion: version))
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
