//
//  MainContentCoordinator+LiveEditing.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProFFI
import TableProTextEngine

extension MainContentCoordinator: LiveTabOwner {
    func liveTabText(_ tabId: UUID) -> String? {
        tabManager.tabs.first { $0.id == tabId }?.content.query
    }

    func flushLiveTab(_ tabId: UUID) {
        flushEditorText(forTab: tabId)
    }

    func setLiveTabText(_ text: String, moving shifts: [PositionShift], of tabId: UUID) {
        tabManager.mutate(tabId: tabId) { $0.content.query = text }
        if !shifts.isEmpty { editorUndoHistories.move(tabId, to: text, through: shifts) }
    }

    func keepInLooseTab(_ text: String, from tabId: UUID) -> Bool {
        guard let tab = tabManager.tabs.first(where: { $0.id == tabId }) else { return false }
        let selected = tabManager.selectedTabId
        tabManager.addTab(
            initialQuery: text,
            title: LiveQueryText.looseTabTitle(tab.content.teamOrigin?.name ?? tab.title),
            keepsTitle: true,
            databaseName: tab.tableContext.databaseName
        )
        let added = tabManager.selectedTabId
        tabManager.selectedTabId = selected
        // The core drops its copy of the text next. It keeps it where this one isn't on the disk, and offers it again.
        if persistence.saveAggregatedSync() { return true }
        if let added, added != selected { closeTabsForRemovedObjects(ids: [added]) }
        return false
    }
}

extension MainContentCoordinator {
    // Nil for a tab that is no query of a vault whose queries can be edited together. One that already is stays itself
    // until it ends.
    func liveOrigin(ofTab tabId: UUID?) -> LiveQueryOrigin? {
        guard let origin = tabManager.tabs.first(where: { $0.id == tabId })?.content.teamOrigin,
              liveQueries.vaultIDs.contains(origin.teamID) else { return nil }
        let saved = teamLibrary.content.query(rowID: origin.rowID)?.query ?? origin.query
        return LiveQueryOrigin(vaultID: origin.teamID, queryID: origin.id, saved: saved)
    }

    func editTogether(_ tabId: UUID) {
        guard let origin = liveOrigin(ofTab: tabId),
              !hostedTabRouting.revealSharedTab(of: origin, besides: tabId) else { return }
        Task { await liveQueries.join(tabId, origin) }
    }

    func startOverTogether(_ tabId: UUID) {
        guard let origin = liveOrigin(ofTab: tabId) else { return }
        let name = tabManager.tabs.first { $0.id == tabId }?.title ?? ""
        Task {
            guard await AlertHelper.confirm(
                title: String(format: String(localized: "Start Over With “%@”?"), name),
                message: String(localized: """
                Everyone who has this query open goes on from the text in their tab. If nobody has, editing together starts \
                again from the saved query, and what wasn't saved is lost.
                """),
                confirmButton: String(localized: "Start Over"),
                window: contentWindow
            ), let origin = liveOrigin(ofTab: tabId) else { return }
            await liveQueries.startOver(tabId, origin)
        }
    }

    func toggleEditTogether(_ tabId: UUID) {
        if liveQueries.session(for: tabId) != nil {
            liveQueries.leave(tabId)
        } else {
            editTogether(tabId)
        }
    }

    func livePersonName(_ account: String) -> String {
        let vaults = TeamVaults.shared
        for team in vaults.teams {
            if let found = vaults.people(of: team.id).first(where: { $0.person.account == account }) {
                return VaultText.name(found.person)
            }
        }
        return TeamMemberKeys.unnamed(account)
    }

    private func managesVault(_ vaultID: String?) -> Bool {
        guard let scope = teamLibrary.vaultScopes.first(where: { $0.id == vaultID }) else { return false }
        let role = TeamVaults.shared.vault(scope.id, of: scope.teamID)?.role
        return role == .owner || role == .admin
    }

    func makeLiveQueries() -> LiveQueries {
        let announcer = LivePeopleAnnouncer()
        let queries = LiveQueries(
            engine: { [weak self] in
                guard let self else { throw CancellationError() }
                return try await teamLibrary.liveEngine()
            },
            presenceChanged: { [weak self] session in
                guard let self else { return }
                let named = session.state.people.map { ($0.account, self.livePersonName($0.account)) }
                announcer.follow(
                    Dictionary(named, uniquingKeysWith: { first, _ in first }),
                    phase: session.state.phase,
                    in: session.tabId
                )
            },
            left: { announcer.forget($0) }
        )
        queries.tabs = self
        queries.hasLost = { [teamLibrary] vault in teamLibrary.hasLost(vault) }
        queries.confirmsRun = { [weak self] warning in
            let question = LiveQueryText.runQuestion(warning)
            return await AlertHelper.confirm(
                title: question.title,
                message: question.message,
                confirmButton: String(localized: "Run"),
                window: self?.contentWindow
            )
        }
        teamLibrary.$liveVaultIDs.removeDuplicates().assign(to: &queries.$vaultIDs)
        return queries
    }

    // The team's query moved on, or took a save. The open text follows the others, not the library.
    func followLiveQuery(_ tab: QueryTab, _ origin: TeamQueryOrigin, _ session: LiveQuerySession) {
        guard teamLibrary.hold(teamID: origin.teamID, queryID: origin.id) == nil,
              let current = teamLibrary.content.query(rowID: origin.rowID) else { return }
        let next = TeamQueryOrigin(current)
        if next != origin {
            let renames = tab.title == origin.name && tab.title != next.name
            tabManager.mutate(tabId: tab.id) { mutable in
                mutable.content.teamOrigin = next
                if renames { mutable.title = next.name }
            }
            if renames { tabManager.markTabRenamed(tab.id) }
            refreshUnsavedIndicator()
        }
        session.savedQueryChanged()
    }

    // Somebody else may have changed the statement after the person read it.
    func confirmLiveRun(onTab tabId: UUID, of range: NSRange?, then run: @escaping () -> Void) {
        let whole = NSRange(location: 0, length: Int.max / 2)
        guard let warning = liveQueries.session(for: tabId)?.runWarning(for: range ?? whole) else {
            run()
            return
        }
        Task {
            guard await liveQueries.confirmsRun(warning), tabManager.selectedTabId == tabId, !tabExecution.isExecuting(tabId) else { return }
            run()
        }
    }

    // MARK: - In the editor's pane

    func liveHeader(forTab tab: QueryTab) -> AnyView? {
        guard let notice = liveQueries.notices[tab.id] else { return nil }
        let tabId = tab.id
        let canStartOver = managesVault(tab.content.teamOrigin?.teamID)
        let text = LiveQueryText.notice(
            notice,
            query: tab.content.teamOrigin?.name ?? tab.title,
            canStartOver: canStartOver,
            names: { [weak self] accounts in accounts.map { self?.livePersonName($0) ?? $0 } }
        )
        let dismiss: (() -> Void)? = switch notice {
        case .ended, .textMoved, .changedWhileAway, .unconfirmed: { [liveQueries] in liveQueries.acknowledge(notice, in: tabId) }
        default: nil
        }
        return AnyView(VStack(alignment: .leading, spacing: 0) {
            LiveQueryNotice(
                text: text, actions: liveActions(for: notice, tabId: tabId, canStartOver: canStartOver), onDismiss: dismiss
            )
            Divider()
        })
    }

    func liveActions(for notice: LiveNotice, tabId: UUID, canStartOver: Bool) -> [PaneAction] {
        let session = liveQueries.session(for: tabId)
        switch notice {
        case .ended where liveOrigin(ofTab: tabId) == nil:
            return []
        case .ended(let end):
            if end.code == "sync.live.snapshot" {
                return canStartOver
                    ? [PaneAction(String(localized: "Start Over…")) { [weak self] in self?.startOverTogether(tabId) }]
                    : []
            }
            return [PaneAction(end.hadJoined ? String(localized: "Join Again") : String(localized: "Try Again")) { [weak self] in
                self?.editTogether(tabId)
            }]
        case .stopped(let end):
            return [PaneAction(end.hadJoined ? String(localized: "Join Again") : String(localized: "Try Again")) {
                session?.joinAgain()
            }]
        case .conflict:
            return [
                PaneAction(String(localized: "Compare…")) { [weak self] in self?.settleLiveConflict(tabId) }
            ]
        case .olderKey:
            return [PaneAction(String(localized: "Keep This Text")) { [liveQueries] in
                liveQueries.acknowledge(notice, in: tabId)
            }]
        case .sendingStopped:
            return [PaneAction(String(localized: "Try Again")) { session?.resumeSending() }]
        case .textMoved, .tooLong, .notStored, .changedWhileAway, .uncompared, .unconfirmed:
            return []
        }
    }

    private func settleLiveConflict(_ tabId: UUID) {
        guard let session = liveQueries.session(for: tabId) else { return }
        let name = tabManager.tabs.first { $0.id == tabId }?.title ?? ""
        Task {
            // Again when somebody saved another text while the person read this one.
            while let saved = session.conflictingText {
                let choice = await AlertHelper.choose(
                    title: String(format: String(localized: "Which Text of “%@” Goes On?"), name),
                    message: String(
                        localized: "This is the saved text. Taking it changes the text here for everyone. The text here stays the one you edit if you keep it."
                    ),
                    detail: saved,
                    choices: [
                        AlertChoice(String(localized: "Keep the Text Here"), isDefault: true),
                        AlertChoice(String(localized: "Take the Saved Text"))
                    ],
                    window: contentWindow
                )
                guard let choice, !session.settleConflict(saved, takingSaved: choice == 1) else { return }
            }
        }
    }

    // Nil where nothing can be edited together, so most tabs draw nothing more.
    func liveFooter(forTab tab: QueryTab) -> AnyView? {
        let tabId = tab.id
        let session = liveQueries.session(for: tabId)
        guard session != nil || liveOrigin(ofTab: tabId) != nil else { return nil }
        return AnyView(VStack(alignment: .leading, spacing: 0) {
            Divider()
            LiveQueryBar(
                session: session,
                isJoining: liveQueries.joining.contains(tabId),
                nameOf: { [weak self] in self?.livePersonName($0) ?? $0 },
                onJoin: { [weak self] in self?.editTogether(tabId) },
                onLeave: { [weak self] in self?.liveQueries.leave(tabId) },
                onGoTo: { person in session?.goTo(person) }
            )
        })
    }
}
