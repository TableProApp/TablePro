import Foundation
import Observation
import TableProConnectionLibrary
import TableProDatabase
import TableProModels
import TableProSSHTransport

@MainActor
@Observable
final class ConnectionCoordinatorStore {
    private(set) var generations: [UUID: Int] = [:]

    private var coordinators: [UUID: ConnectionCoordinator] = [:]
    private var removedRecords: [UUID: DatabaseConnection] = [:]
    private var isHoldingRebuilds = false
    private var heldRebuilds: [UUID: Bool] = [:]
    private let connectionManager: ConnectionManager

    init(connectionManager: ConnectionManager) {
        self.connectionManager = connectionManager
    }

    func generation(for id: UUID) -> Int {
        generations[id, default: 0]
    }

    func coordinator(for connection: DatabaseConnection, appState: AppState) -> ConnectionCoordinator {
        if let existing = coordinators[connection.id] { return existing }
        let created = ConnectionCoordinator(connection: connection, appState: appState)
        created.restorePersistedState()
        coordinators[connection.id] = created
        return created
    }

    func existing(_ id: UUID) -> ConnectionCoordinator? {
        coordinators[id]
    }

    // Ends the session in every window that shares it; opening the connection again dials anew.
    func disconnect(_ id: UUID) {
        invalidate(id)
    }

    func presentedRecord(for id: UUID, in connections: [DatabaseConnection]) -> DatabaseConnection? {
        connections.first { $0.id == id } ?? coordinators[id]?.connection ?? removedRecords[id]
    }

    func discardRemovedRecords() {
        removedRecords.removeAll()
    }

    func invalidate(_ id: UUID, droppingSession: Bool = true) {
        guard !isHoldingRebuilds else {
            heldRebuilds[id] = heldRebuilds[id, default: false] || droppingSession
            return
        }
        rebuild(id, droppingSession: droppingSession)
    }

    // A closed window lets go of every connection it showed, an unsaved row edit's hold on a redial included.
    func retireAll() {
        let retired = coordinators.values
        coordinators.removeAll()
        heldRebuilds.removeAll()
        for coordinator in retired {
            coordinator.retire()
        }
    }

    func holdRebuilds(_ isHolding: Bool) {
        isHoldingRebuilds = isHolding
        guard !isHolding else { return }
        let released = heldRebuilds
        heldRebuilds.removeAll()
        for (id, droppingSession) in released {
            rebuild(id, droppingSession: droppingSession)
        }
    }

    // `AppState.redialRequests`, which every window's store follows. AppState ended the session already, so a rebuild
    // here never ends the one another window opened since.
    func redial(from old: [UUID: Int], to new: [UUID: Int]) {
        for (id, count) in new where old[id] != count {
            invalidate(id, droppingSession: false)
        }
    }

    // A record that dials another way is rebuilt through `redial`, once AppState ended its session: each window ending it
    // here would end the one another window opened since.
    func reconcile(from old: [DatabaseConnection], to new: [DatabaseConnection]) {
        for change in ConnectionRecordChange.changes(from: old, to: new) {
            switch change {
            case .edited(let record), .redialed(let record):
                coordinators[record.id]?.adopt(record)
            case .removed(let id):
                remove(id)
            }
        }
    }

    private func rebuild(_ id: UUID, droppingSession: Bool) {
        let retired = coordinators.removeValue(forKey: id)
        retired?.retire()
        generations[id, default: 0] += 1
        guard droppingSession else { return }
        dropSession(of: retired, id)
    }

    private func remove(_ id: UUID) {
        heldRebuilds[id] = nil
        let retired = coordinators.removeValue(forKey: id)
        if let retired {
            removedRecords[id] = retired.connection
            retired.retire()
        }
        dropSession(of: retired, id)
    }

    // An import holding the session ends its own transaction first; the edit's drop lands once it has.
    private func dropSession(of retired: ConnectionCoordinator?, _ id: UUID) {
        guard let retired else {
            endSession(id)
            return
        }
        retired.afterImport { [weak self] in
            retired.dropSession()
            self?.endSession(id)
        }
    }

    private func endSession(_ id: UUID) {
        let manager = connectionManager
        Task { await manager.disconnect(id) }
    }
}

nonisolated enum ConnectionRecordChange: Equatable, Sendable {
    case edited(DatabaseConnection)
    case redialed(DatabaseConnection)
    case removed(UUID)

    static func changes(from old: [DatabaseConnection], to new: [DatabaseConnection]) -> [ConnectionRecordChange] {
        let current = Dictionary(new.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        var seen: Set<UUID> = []
        return old.compactMap { previous in
            guard seen.insert(previous.id).inserted else { return nil }
            guard let record = current[previous.id] else { return .removed(previous.id) }
            guard !record.isSameRecord(as: previous) else { return nil }
            return record.dialsTheSameWay(as: previous) ? .edited(record) : .redialed(record)
        }
    }
}

nonisolated extension DatabaseConnection {
    func dialsTheSameWay(as other: DatabaseConnection) -> Bool {
        type == other.type
            && host == other.host
            && port == other.port
            && username == other.username
            && StoredFilePath.sameText(database, other.database)
            && sshEnabled == other.sshEnabled
            && sshConfiguration == other.sshConfiguration
            && (!sshEnabled || tunnelSignsInTheSameWay(as: other))
            && sslDialed == other.sslDialed
            && StoredFilePath.sameText(dialedFields, other.dialedFields)
            && isSample == other.isSample
    }

    // This record with `other`'s dial, for a session `other` opened that stays until its redial: what the record says
    // about everything else, its Safe Mode first, applies to that session at once.
    func dialing(like other: DatabaseConnection) -> DatabaseConnection {
        var kept = self
        kept.type = other.type
        kept.host = other.host
        kept.port = other.port
        kept.username = other.username
        kept.database = other.database
        kept.sshEnabled = other.sshEnabled
        kept.sshConfiguration = other.sshConfiguration
        kept.sshProfileId = other.sshProfileId
        kept.sshRoute = other.sshRoute
        kept.sslEnabled = other.sslEnabled
        kept.sslConfiguration = other.sslConfiguration
        kept.isSample = other.isSample
        var fields = other.dialedFields
        fields[ConnectionEnvironment.fieldKey] = additionalFields[ConnectionEnvironment.fieldKey]
        kept.additionalFields = fields
        return kept
    }

    // The environment labels the record and no driver reads it.
    private var dialedFields: [String: String] {
        additionalFields.filter { $0.key != ConnectionEnvironment.fieldKey }
    }

    // The profile supplies the tunnel's password and TOTP secret, and the Mac's route, while it applies, its hops.
    private func tunnelSignsInTheSameWay(as other: DatabaseConnection) -> Bool {
        sshProfileId == other.sshProfileId
            && sshConfiguration?.routeInEffect(sshRoute) == other.sshConfiguration?.routeInEffect(other.sshRoute)
    }

    // Compared as the driver dials, so a change that dials the same way keeps the session.
    private var sslDialed: DriverSSLConfiguration {
        DriverSSLConfiguration(sslEnabled: sslEnabled, configuration: sslConfiguration)
    }
}
