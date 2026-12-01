import Foundation
import os
@testable import TablePro
import TableProPluginKit
import Testing

private final class NamelessDriver: PluginDriverStub, @unchecked Sendable {}

private final class NamedDriver: PluginDriverStub, @unchecked Sendable {
    private let connected = OSAllocatedUnfairLock(initialState: false)

    var serverIdentity: PluginServerIdentity? {
        connected.withLock { $0 } ? PluginServerIdentity(product: "MariaDB", version: "11.4.5") : nil
    }

    func connect() async throws { connected.withLock { $0 = true } }
    func disconnect() { connected.withLock { $0 = false } }
}

// Names its product whether or not it is connected, and drops the version once it disconnects.
private final class ForgetfulDriver: PluginDriverStub, @unchecked Sendable {
    private let connected = OSAllocatedUnfairLock(initialState: false)

    var serverIdentity: PluginServerIdentity? {
        connected.withLock { $0 }
            ? PluginServerIdentity(product: "Oracle Database", version: "19.22.0.0.0")
            : PluginServerIdentity(product: "Oracle Database")
    }

    func connect() async throws { connected.withLock { $0 = true } }
    func disconnect() { connected.withLock { $0 = false } }
}

struct PluginDriverAdapterServerIdentityTests {
    @Test("No server is named before a connect")
    func nothingBeforeConnect() {
        let connection = TestFixtures.makeConnection(type: .postgresql)
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: NamelessDriver())
        #expect(adapter.serverIdentity == nil)
    }

    @Test("A plugin that names no server stands in with the connection type, without a version")
    func fallsBackToTheType() async throws {
        let connection = TestFixtures.makeConnection(type: .postgresql)
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: NamelessDriver())
        try await adapter.connect()
        #expect(adapter.serverIdentity == PluginServerIdentity(product: "PostgreSQL"))
    }

    @Test("What a plugin says while disconnected never replaces what its connect read")
    func disconnectedPluginIsNotAsked() async throws {
        let connection = TestFixtures.makeConnection(type: .oracle)
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: ForgetfulDriver())
        #expect(adapter.serverIdentity == nil)
        try await adapter.connect()
        adapter.disconnect()
        #expect(adapter.serverIdentity == PluginServerIdentity(product: "Oracle Database", version: "19.22.0.0.0"))
    }

    @Test("The plugin's own server wins over the type, and outlives the disconnect")
    func pluginIdentityIsKept() async throws {
        let connection = TestFixtures.makeConnection(type: .mysql)
        let adapter = PluginDriverAdapter(connection: connection, pluginDriver: NamedDriver())
        try await adapter.connect()
        #expect(adapter.serverIdentity == PluginServerIdentity(product: "MariaDB", version: "11.4.5"))
        adapter.disconnect()
        #expect(adapter.serverIdentity == PluginServerIdentity(product: "MariaDB", version: "11.4.5"))
    }
}
