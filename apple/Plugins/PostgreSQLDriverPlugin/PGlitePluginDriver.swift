//
//  PGlitePluginDriver.swift
//  PostgreSQLDriverPlugin
//
//  PGlite PluginDatabaseDriver implementation. PGlite is PostgreSQL 17 compiled to
//  WASM, reached over its socket server (@electric-sql/pglite-socket), so it reuses
//  PostgreSQLPluginDriver's introspection. It is single-connection: query cancellation
//  is a protocol no-op and a second connection is refused, so this driver suppresses
//  the wire-level cancel and drops the cancelQuery capability.
//

import Foundation
import TableProPluginKit

final class PGlitePluginDriver: PostgreSQLPluginDriver {
    private let connectHost: String
    private let connectPort: Int

    init(config: DriverConnectionConfig) {
        self.connectHost = config.host
        self.connectPort = config.port
        super.init(config: config, singleConnectionMode: true)
    }

    // pglite-socket 0.2.19 (PGlite 0.5.16) never reads CopyData: a COPY FROM STDIN, psql's too, loses the connection.
    override var capabilities: PluginCapabilities {
        super.capabilities.subtracting([.cancelQuery, .copyFromStandardInput])
    }

    override var tunesCommunitySession: Bool { false }

    // pldebugger is a server C extension and needs a second session; PGlite has neither.
    override var canDebugRoutines: Bool { false }
    override var canRunRoutines: Bool { false }
    // A second session would open a different, empty database, so a NOTIFY from the person's session never arrives.
    override var canFollowNotifications: Bool { false }

    override func connect() async throws {
        do {
            try await super.connect()
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw PGliteConnectFailure.presented(error, host: connectHost, port: connectPort)
        }
    }
}
