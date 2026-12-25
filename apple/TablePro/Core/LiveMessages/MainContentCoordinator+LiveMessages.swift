//
//  MainContentCoordinator+LiveMessages.swift
//  TablePro
//

import AppKit
import Foundation
import SwiftUI
import TableProPluginKit

extension MainContentCoordinator {
    // Answers without I/O, so a menu validation can ask. The subscription itself runs on connections of its own.
    private var liveMessaging: (any PluginDatabaseDriver & PluginLiveMessaging)? {
        guard AppModuleSettings.shared.isEnabled(.liveMessages),
              connection.type.supportsConnectionPooling,
              let messaging = services.databaseManager.driver(for: connectionId)?.plugin
                as? any PluginDatabaseDriver & PluginLiveMessaging,
              messaging.liveMessageKind != nil
        else { return nil }
        return messaging
    }

    func canOpenLiveMessages() -> Bool {
        liveMessaging != nil && services.databaseManager.session(for: connectionId)?.isConnected == true
    }

    func openLiveMessages() {
        guard let kind = liveMessaging?.liveMessageKind else { return }
        let suggested = kind == .topics ? tabManager.selectedTab?.tableContext.tableName : nil
        let setup = RoutineDebugSetup()
        Task {
            let request = await RoutineDebugSheet.present(on: self, setup: setup) { finish in
                LiveMessageStartSheet(kind: kind, suggestedChannel: suggested ?? "", onFinish: finish)
            }
            guard let request else { return }
            openLiveMessageTab(kind: kind, request: request)
        }
    }

    var activeLiveMessageSource: LiveMessageInspectorSource? {
        guard let tab = tabManager.selectedTab, tab.tabType == .liveMessages else { return nil }
        return LiveMessageInspectorSource(tabId: tab.id)
    }

    // The same channels again in the same tab, after the subscription ended or the tab was restored without one.
    func listenAgain(inTab tabId: UUID) {
        guard let ended = LiveMessageSessions.shared.controller(forTab: tabId) else {
            openLiveMessages()
            return
        }
        guard let controller = makeLiveMessageController(
            kind: ended.kind, request: ended.request, scope: ended.scope ?? browseScope
        ) else { return }
        LiveMessageSessions.shared.end(tabId: tabId)
        LiveMessageSessions.shared.register(controller, tabId: tabId, connectionId: connectionId)
        controller.start()
    }

    // Not a user close: nothing goes to Reopen Closed Tab and the saved tab set is left alone.
    func closeLiveMessageTabs() {
        let ids = tabManager.tabs.filter { $0.tabType == .liveMessages }.map(\.id)
        for id in ids where tabManager.tabs.contains(where: { $0.id == id }) {
            tabManager.closeTab(id: id)
        }
    }

    private func openLiveMessageTab(kind: PluginLiveMessageKind, request: PluginLiveSubscriptionRequest) {
        guard let controller = makeLiveMessageController(kind: kind, request: request, scope: browseScope) else { return }
        let tabId = UUID()
        LiveMessageSessions.shared.register(controller, tabId: tabId, connectionId: connectionId)
        tabManager.addLiveMessagesTab(id: tabId, title: LiveMessageController.title(for: request))
        controller.start()
    }

    // Read again each time: the module may have gone off, or the connection dropped, while a sheet was up.
    private func makeLiveMessageController(
        kind: PluginLiveMessageKind,
        request: PluginLiveSubscriptionRequest,
        scope: DatabaseScope?
    ) -> LiveMessageController? {
        guard let messaging = liveMessaging, let scope else { return nil }
        let controller = LiveMessageController(
            kind: kind,
            request: request,
            connectionId: connectionId,
            databaseType: connection.type,
            services: services,
            gate: executionGate,
            makeSource: { LiveMessageSessionSource.live(scope: scope) },
            subscribe: { source in try await messaging.subscribe(request, sessions: source) }
        )
        controller.scope = scope
        return controller
    }
}
