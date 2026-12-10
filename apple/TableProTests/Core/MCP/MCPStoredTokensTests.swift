//
//  MCPStoredTokensTests.swift
//  TableProTests
//

import Foundation
import TableProMCP
import TableProTestSupport
import Testing

@testable import TablePro

private final class CountingCredentialStore: MCPTokenCredentialStoring, @unchecked Sendable {
    private let lock = NSLock()
    private let blob: MCPTokenBlob
    private var writes = 0
    private var deletes = 0

    init(_ blob: MCPTokenBlob) {
        self.blob = blob
    }

    var changeCount: Int {
        lock.withLock { writes + deletes }
    }

    func read() -> MCPTokenBlob {
        blob
    }

    @discardableResult
    func write(_ data: Data) -> Bool {
        lock.withLock { writes += 1 }
        return true
    }

    func delete() {
        lock.withLock { deletes += 1 }
    }
}

struct MCPStoredTokensTests {
    private func token(
        _ name: String,
        bridge: Bool = false,
        agent: Bool = false,
        expiresAt: Date? = nil
    ) -> MCPAuthToken {
        MCPAuthToken(
            id: UUID(),
            name: name,
            prefix: "tp_abc12",
            tokenHash: "hash-\(name)",
            salt: "salt",
            permissions: .readWrite,
            connectionAccess: .all,
            createdAt: Date(timeIntervalSince1970: 1_700_000_000),
            lastUsedAt: nil,
            expiresAt: expiresAt,
            isActive: true,
            isBridgeCredential: bridge,
            isClaudeAgentCredential: agent
        )
    }

    @Test("Stored tokens list without the bridge and agent credentials TablePro mints itself")
    func listsOnlyUserManagedTokens() throws {
        let stored = [
            token("Cursor"),
            token(MCPTokenStore.stdioBridgeTokenName, bridge: true),
            token(MCPTokenStore.claudeAgentTokenName, agent: true),
            token("Raycast")
        ]
        let data = try MCPTokenStore.encodeStored(tokens: stored, undecoded: [])
        let credentials = CountingCredentialStore(.found(data))

        let listed = try #require(MCPTokenStore.storedUserTokens(credentialStore: credentials))

        #expect(listed.map(\.name) == ["Cursor", "Raycast"])
    }

    @Test("Reading stored tokens never writes the Keychain, even when a start would clean them up")
    func readingNeverWrites() throws {
        let expiredAgent = token(
            MCPTokenStore.claudeAgentTokenName,
            agent: true,
            expiresAt: Date(timeIntervalSince1970: 1)
        )
        let data = try MCPTokenStore.encodeStored(
            tokens: [token("Cursor"), token("bridge", bridge: true), expiredAgent],
            undecoded: []
        )
        let credentials = CountingCredentialStore(.found(data))

        _ = MCPTokenStore.storedUserTokens(credentialStore: credentials)

        #expect(credentials.changeCount == 0)
    }

    @Test("No stored item reads as no tokens, and an unreadable one as unknown")
    func missingAndUnreadable() {
        #expect(MCPTokenStore.storedUserTokens(credentialStore: CountingCredentialStore(.missing))?.isEmpty == true)
        #expect(MCPTokenStore.storedUserTokens(credentialStore: CountingCredentialStore(.unreadable)) == nil)
    }

    @Test("Settings lists stored tokens while the server is stopped, read only")
    @MainActor
    func settingsListsTokensWhileStopped() async throws {
        let manager = MCPServerManager(isEnabled: { false })
        let stored = [token("Cursor"), token("Raycast")]
        let model = MCPSettingsModel(manager: manager, readStoredTokens: { stored })

        // Activating loads the list itself, and a newer load supersedes an older one.
        model.activate()
        try await waitUntil { model.hasLoadedTokens }

        #expect(manager.tokenStore == nil)
        #expect(model.tokens.map(\.name) == ["Cursor", "Raycast"])
        #expect(model.tokensUnreadable == false)
        #expect(model.canManageTokens == false)
    }

    @Test("A stopped server cannot revoke or delete a listed token")
    @MainActor
    func stoppedServerRefusesChanges() async throws {
        let manager = MCPServerManager(isEnabled: { false })
        let listed = token("Cursor")
        let model = MCPSettingsModel(manager: manager, readStoredTokens: { [listed] })
        await model.reloadTokens()

        #expect(await model.revoke([listed.id]) == .serverNotRunning)
        #expect(await model.delete([listed.id]) == .serverNotRunning)
    }

    @Test("An unreadable Keychain is reported, not shown as an empty list")
    @MainActor
    func unreadableKeychainIsReported() async {
        let model = MCPSettingsModel(manager: MCPServerManager(isEnabled: { false }), readStoredTokens: { nil })

        await model.reloadTokens()

        #expect(model.tokensUnreadable)
        #expect(model.tokens.isEmpty)
        #expect(model.hasLoadedTokens)
    }
}
