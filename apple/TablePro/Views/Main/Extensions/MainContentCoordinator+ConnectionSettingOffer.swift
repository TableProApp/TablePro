//
//  MainContentCoordinator+ConnectionSettingOffer.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension MainContentCoordinator {
    func settingLabel(for offer: ConnectionSettingOffer) -> String {
        services.pluginManager.additionalConnectionFields(for: connection.type)
            .first { $0.id == offer.fieldId }?.label ?? offer.fieldId
    }

    // The setting is the connection's, so it is saved and the session reconnects with it. A connection opened from a
    // file and never saved keeps it for this session only.
    func turnOnConnectionSetting(_ offer: ConnectionSettingOffer) {
        let label = settingLabel(for: offer)
        let connectionId = connection.id
        let name = connection.name
        let window = contentWindow
        Task { @MainActor in
            guard await AlertHelper.confirm(
                title: String(format: String(localized: "Turn on %@ for “%@”?"), label, name),
                message: String(localized: "Turn it on only for a database you trust. TablePro reconnects to apply it."),
                confirmButton: String(localized: "Turn On and Reconnect"),
                window: window
            ) else { return }
            services.connectionStorage.mutateConnections(ids: [connectionId]) {
                $0.additionalFields[offer.fieldId] = "true"
            }
            services.databaseManager.updateSession(connectionId) {
                $0.connection.additionalFields[offer.fieldId] = "true"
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
}
