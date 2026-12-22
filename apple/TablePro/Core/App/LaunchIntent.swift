import Foundation
import TableProImport

internal enum LaunchIntent: @unchecked Sendable {
    case openConnection(UUID)
    case openTable(
        connectionId: UUID,
        database: String?,
        schema: String?,
        table: String,
        isView: Bool,
        objectType: TableInfo.TableType? = nil
    )
    case openQuery(connectionId: UUID, sql: String)
    case openAssistant(connectionId: UUID)
    case importConnection(ConnectionBundle)
    case openSQLFile(URL)
    case openDatabaseFile(URL, DatabaseType)
    case openDataFile(URL)
    case openConnectionShare(URL)
    case openSharedLink(token: String)
    case pairIntegration(PairingRequest)
    case startMCPServer
    // nil opens the last-used pane.
    case openSettings(SettingsLocation?)
    case showAcknowledgements
    case openDatabaseURL(URL)
    case installPlugin(URL)
    case reopenClosedTab(RecentlyClosedTabEntry)

    internal var targetConnectionId: UUID? {
        switch self {
        case .openConnection(let id),
             .openTable(let id, _, _, _, _, _),
             .openQuery(let id, _),
             .openAssistant(let id):
            return id
        case .reopenClosedTab(let entry):
            return entry.connectionId
        case .openDatabaseURL,
             .openDatabaseFile,
             .openDataFile,
             .openSQLFile,
             .importConnection,
             .openConnectionShare,
             .openSharedLink,
             .pairIntegration,
             .startMCPServer,
             .openSettings,
             .showAcknowledgements,
             .installPlugin:
            return nil
        }
    }
}
