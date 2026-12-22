//
//  MainContentCoordinator+ConnectionSettingOffer.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit

extension ConnectionSettingOffer {
    private var boundGrant: FileBoundGrant? { FileBoundGrant.all.first { $0.fieldId == fieldId } }

    // Nil for a setting that holds whatever the connection opens.
    func file(openedBy connection: DatabaseConnection) -> String? {
        guard let boundGrant, boundGrant == connection.fileBoundGrant else { return nil }
        return connection.openedFile(of: boundGrant)
    }

    // A connection that no longer opens the file the person agreed to stays as it is. The access is given in the
    // connection's own spelling of that file, which is the one it is checked against. The same stored spelling is the
    // same file, a `~/` path `namesSameFile` cannot place included.
    func turnOn(in connection: inout DatabaseConnection, for file: String?) {
        guard let boundGrant else {
            connection.additionalFields[fieldId] = "true"
            return
        }
        guard let file, let opened = self.file(openedBy: connection),
              StoredFilePath.sameText(opened, file) || StoredFilePath.namesSameFile(opened, file)
        else { return }
        connection.additionalFields = boundGrant.setting(true, for: opened, in: connection.additionalFields)
    }
}

extension MainContentCoordinator {
    func settingLabel(for offer: ConnectionSettingOffer) -> String {
        services.pluginManager.additionalConnectionFields(for: connection.type)
            .first { $0.id == offer.fieldId }?.label ?? offer.fieldId
    }

    // The setting is the connection's, so it is saved and the session reconnects with it. A connection opened from a
    // file and never saved, or one that names another file by now, keeps it for this session only. A failed save leaves
    // the session as it was: on there, the setting would be gone at the next open without a word.
    func turnOnConnectionSetting(_ offer: ConnectionSettingOffer) {
        let label = settingLabel(for: offer)
        let connectionId = connection.id
        let opened = services.databaseManager.session(for: connectionId)?.connection ?? connection
        let name = opened.name
        let file = offer.file(openedBy: opened)
        let window = contentWindow
        Task { @MainActor in
            guard await AlertHelper.confirm(
                title: String(format: String(localized: "Turn on %@ for “%@”?"), label, name),
                message: Self.turnOnSettingMessage(file: file),
                confirmButton: String(localized: "Turn On and Reconnect"),
                window: window
            ) else { return }
            guard services.connectionStorage.mutateConnections(ids: [connectionId], {
                offer.turnOn(in: &$0, for: file)
            }) else {
                AlertHelper.showError(
                    title: String(localized: "Couldn't Save"),
                    message: String(format: String(localized: "The connection could not be saved, so %@ is still off."), label),
                    window: window
                )
                return
            }
            services.databaseManager.updateSession(connectionId) {
                offer.turnOn(in: &$0.connection, for: file)
            }
            for tab in tabManager.tabs where tab.execution.settingOffer == offer {
                tabManager.mutate(tabId: tab.id) { $0.execution.settingOffer = nil }
            }
            do {
                try await services.databaseManager.reconnectSession(connectionId)
            } catch {
                AlertHelper.showError(error, title: String(localized: "Couldn't Reconnect"), window: window)
            }
        }
    }

    static func turnOnSettingMessage(file: String?) -> String {
        guard let file else {
            return String(localized: "Turn it on only for a database you trust. TablePro reconnects to apply it.")
        }
        return String(
            format: String(localized: """
                It applies to “%@” only, not to another file this connection opens later. Turn it on only for a \
                database you trust. TablePro reconnects to apply it.
                """),
            (file as NSString).abbreviatingWithTildeInPath
        )
    }
}
