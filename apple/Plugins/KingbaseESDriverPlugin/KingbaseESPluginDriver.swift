import Foundation
import os
import TableProPluginKit
import TableProPostgreSQLCore

final class KingbaseESPluginDriver: PostgreSQLPluginDriver, @unchecked Sendable {
    private let mode = OSAllocatedUnfairLock(initialState: KingbaseESCompatibilityMode.postgreSQL)
    private let reportedVersion = OSAllocatedUnfairLock<String?>(initialState: nil)

    override var sessionLexicalState: PluginSessionLexicalState? {
        guard let inherited = super.sessionLexicalState else { return nil }
        let modeFeatures = mode.withLock { $0 }.lexicalFeatures
        return PluginSessionLexicalState(
            determined: inherited.determined.union(KingbaseESCompatibilityMode.lexicalFeaturesItDecides),
            enabled: inherited.enabled.union(modeFeatures)
        )
    }

    override var serverIdentity: PluginServerIdentity? {
        guard core.serverVersionNumber > 0 else { return nil }
        let reported = reportedVersion.withLock { $0 }
        return PluginServerIdentity(
            product: "KingbaseES",
            version: reported.flatMap(PostgreSQLServerRelease.kingbaseVersion(fromVersionText:)),
            report: reported
        )
    }

    override var tunesCommunitySession: Bool { false }

    override var canRunRoutines: Bool { false }

    // Not measured against a KingbaseES catalog yet, so no Extensions group.
    override var serverObjectKinds: [PluginServerObjectKind] { [] }

    override func probeAfterConnect() async throws {
        let result = try await catalogRead(KingbaseESCompatibilityMode.probeQuery)
        let detected = try KingbaseESCompatibilityMode(setting: result.rows.first?.first?.asText)
        mode.withLock { $0 = detected }
        let version = try? await catalogRead("SELECT pg_catalog.version()").rows.first?.first?.asText
        reportedVersion.withLock { $0 = version }
        try await super.probeAfterConnect()
    }
}
