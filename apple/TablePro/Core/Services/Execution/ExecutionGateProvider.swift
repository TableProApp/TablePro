//
//  ExecutionGateProvider.swift
//  TablePro
//

import Combine
import Foundation
import TableProPluginKit
import TableProSQLGrammar

internal enum ExecutionGateProvider {
    /// A driver that declares no read-only mode gets every statement treated as a write, unless the
    /// classifier can prove reads on its engine. The declaration stays the fallback for an engine the
    /// classifier does not know.
    static func forcesWrite(_ databaseType: DatabaseType, supportsReadOnlyMode: Bool) -> Bool {
        !supportsReadOnlyMode && !QueryClassifier.enginesWithProvenReads.contains(databaseType)
    }

    // The level the gate decides with. A run reads it here too, so the statement carries the level it was approved under.
    @MainActor
    static func effectiveSafeModeLevel(for connectionId: UUID, in manager: DatabaseManager? = nil) -> SafeModeLevel {
        let manager = manager ?? .shared
        let connectionLevel: SafeModeLevel
        // A session whose database is down keeps the level in force, which its stored connection may not have.
        if let session = manager.session(for: connectionId) {
            connectionLevel = session.safeModeLevel
        } else if case .stored(let connection) = manager.connectionState(connectionId) {
            connectionLevel = connection.safeModeLevel
        } else {
            connectionLevel = .silent
        }
        return ManagedPolicyResolver.effectiveSafeModeLevel(
            connectionLevel: connectionLevel,
            policy: ManagedPolicyReader.shared
        )
    }

    @MainActor
    static func runsAtReadOnly(_ connectionId: UUID, in manager: DatabaseManager? = nil) -> Bool {
        effectiveSafeModeLevel(for: connectionId, in: manager).blocksAllWrites
    }

    // For a control the gate would refuse: its state now, then again whenever the session changes, its level included,
    // or a configuration profile changes the minimum. The policy's publisher sends its value at once.
    @MainActor
    static func readOnlyUpdates(for connectionId: UUID, services: AppServices) -> AnyPublisher<Bool, Never> {
        let manager = services.databaseManager
        return services.appEvents.connectionStatusChanged
            .filter { $0.connectionId == connectionId }
            .map { _ in () }
            .merge(with: ManagedPolicyCenter.shared.$snapshot.map { _ in () })
            .map { runsAtReadOnly(connectionId, in: manager) }
            .removeDuplicates()
            .eraseToAnyPublisher()
    }

    @MainActor
    static func readOnlyFunctionPolicy(
        connectionId: UUID,
        databaseType: DatabaseType,
        in manager: DatabaseManager? = nil
    ) -> ReadOnlyFunctionPolicy {
        let state = (manager ?? .shared).connectionState(connectionId)
        let (liveDriver, connection): (DatabaseDriver?, DatabaseConnection?) = switch state {
        case .live(let driver, let session): (driver, session.connection)
        case .stored(let stored): (nil, stored)
        case .unknown: (nil, nil)
        }
        let floor: SafeModeLevel? = if let connection {
            AgentModeSafeModeFloor.effectiveFloor(for: connection)?.level
        } else {
            ManagedPolicyResolver.minimumSafeModeLevel(policy: ManagedPolicyReader.shared)
        }
        return ReadOnlyFunctionPolicy(
            functionsCanWrite: liveDriver?.enforcesReadOnlyMode != true
                && PluginMetadataRegistry.queryFunctionsCanWrite.contains(databaseType),
            floor: floor
        )
    }

    // A session holding a transaction or a table lock runs a read as it is, since the read-only mode would end what it
    // holds, so a function the read calls is checked as on a driver without the mode.
    static func liveReadOnlyFunctionPolicy(
        connectionId: UUID,
        databaseType: DatabaseType,
        in manager: DatabaseManager? = nil
    ) async -> ReadOnlyFunctionPolicy {
        let (policy, driver): (ReadOnlyFunctionPolicy, DatabaseDriver?) = await MainActor.run {
            let policy = readOnlyFunctionPolicy(connectionId: connectionId, databaseType: databaseType, in: manager)
            guard case .live(let driver, _) = (manager ?? .shared).connectionState(connectionId) else {
                return (policy, nil)
            }
            return (policy, driver)
        }
        guard !policy.functionsCanWrite, PluginMetadataRegistry.queryFunctionsCanWrite.contains(databaseType),
              let driver
        else { return policy }
        var live = policy
        live.functionsCanWrite = await driver.heldSessionTransactionState() != .idle
        return live
    }

    static let shared: ExecutionGate = DefaultExecutionGate(
        confirming: AlertOperationConfirming(),
        authenticating: BiometricOperationAuthenticating(),
        safeModeLevelResolver: { connectionId in
            await effectiveSafeModeLevel(for: connectionId)
        },
        forcesWriteResolver: { databaseType in
            let supportsReadOnlyMode = await MainActor.run {
                PluginManager.shared.supportsReadOnlyMode(for: databaseType)
            }
            return forcesWrite(databaseType, supportsReadOnlyMode: supportsReadOnlyMode)
        },
        connectionNameResolver: { connectionId in
            await MainActor.run {
                switch DatabaseManager.shared.connectionState(connectionId) {
                case .live(_, let session):
                    return session.connection.name
                case .stored(let connection):
                    return connection.name
                case .unknown:
                    return nil
                }
            }
        },
        readOnlyFunctionPolicyResolver: { connectionId, databaseType in
            await liveReadOnlyFunctionPolicy(connectionId: connectionId, databaseType: databaseType)
        },
        bareNameCallResolver: { request, reading in
            await callsBareFunction(request, reading: reading)
        }
    )

    static let callableCatalog = SQLCallableCatalogCache()

    // Asks the session's catalog. A catalog that cannot be read leaves the name unexplained, so it counts as a call.
    static func callsBareFunction(
        _ request: OperationRequest,
        reading: SQLBareNameReading,
        catalog: SQLCallableCatalogCache = callableCatalog,
        metadata: (any ScopedMetadataProviding)? = nil
    ) async -> Bool {
        let (provider, resolved) = await MainActor.run {
            let provider: any ScopedMetadataProviding = metadata ?? DatabaseManager.shared
            return (provider, request.scope ?? request.runsIn ?? provider.browseScope(for: request.connectionId))
        }
        guard let scope = resolved else { return true }
        do {
            return try await catalog.callsFunction(reading, connectionId: scope.connectionId, schema: scope.schema) { query in
                try await provider.withMetadataRead(scope: scope, workload: .interactive) { driver in
                    try await driver.executeCatalogRead(query: query).rows.map { row in
                        row.map { cell -> String? in
                            switch cell {
                            case .null: return nil
                            case .text(let text): return text
                            case .bytes(let data): return String(bytes: data, encoding: .utf8)
                            }
                        }
                    }
                }
            }
        } catch {
            return true
        }
    }
}
