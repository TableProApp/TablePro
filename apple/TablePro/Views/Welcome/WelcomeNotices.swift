//
//  WelcomeNotices.swift
//  TablePro
//

import SwiftUI
import TableProFFI
import TableProSyncTransport

internal struct WelcomeNotice: Equatable {
    internal enum Kind: Equatable {
        case license
        case sync
        case teamLibrarySync
        case teamLibraryWait
        case syncKeys
        case conflicts
        case approvals
        case whatsNew
        case damagedStore
        case teamLibraryPublish
    }

    internal let kind: Kind
    internal let severity: NoticeSeverity
    internal let message: String
    internal let detail: String?
}

internal enum WelcomeNotices {
    // One bar over the list: the most severe notice, and among equals the one listed first.
    internal static func first(of candidates: [WelcomeNotice?]) -> WelcomeNotice? {
        candidates.compactMap { $0 }.enumerated()
            .min { lhs, rhs in
                let left = rank(lhs.element.severity)
                let right = rank(rhs.element.severity)
                return left == right ? lhs.offset < rhs.offset : left < right
            }?
            .element
    }

    private static func rank(_ severity: NoticeSeverity) -> Int {
        switch severity {
        case .error: 0
        case .warning: 1
        case .info: 2
        case .success: 3
        }
    }
}

internal struct WelcomeNoticeArea: View {
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @ObservedObject private var syncCoordinator = SyncProviderCoordinator.shared
    @ObservedObject private var moves = ProviderMoves.shared
    @ObservedObject private var approvals = SyncApprovalsModel.shared
    @ObservedObject private var teamLibrary = TeamLibrary.shared
    @ObservedObject private var conflicts = TeamLibrary.shared.conflicts
    @ObservedObject private var damagedStores = DamagedStoreNotice.shared
    @ObservedObject private var teamLibraryPublish = TeamLibraryPublishNotice.shared
    let resolveConflicts: @MainActor @Sendable () -> Void

    // Captured once: the same appearance that reads the stored value overwrites it.
    @State private var showsWhatsNew: Bool?
    @State private var reviewsApprovals = false

    var body: some View {
        Group {
            if let notice = current {
                NoticeBar(
                    severity: notice.severity,
                    message: notice.message,
                    detail: notice.detail,
                    actions: actions(for: notice),
                    messageLineLimit: 2,
                    detailLineLimit: 4,
                    onDismiss: dismissal(for: notice)
                )
                .accessibilityIdentifier("welcome-notice")
            }
        }
        .onAppear(perform: recordAppVersion)
        .sheet(isPresented: $reviewsApprovals) {
            SyncApprovalReviewSheet(model: approvals)
        }
    }

    private var current: WelcomeNotice? {
        WelcomeNotices.first(of: [
            damagedStore, license, sync, teamLibrarySync, syncKeys, waitYields ? nil : teamLibraryWait, conflictsNotice,
            approvalsNotice, teamLibraryPublishNotice, whatsNew, waitYields ? teamLibraryWait : nil,
        ])
    }

    private var teamLibrarySync: WelcomeNotice? {
        guard case .failed(let failure) = teamLibrary.status else { return nil }
        return WelcomeNotice(
            kind: .teamLibrarySync,
            severity: .warning,
            message: String(localized: "Couldn't Sync the Team Library"),
            detail: TeamLibrarySyncDescription.failure(failure)
        )
    }

    private var teamLibraryWait: WelcomeNotice? {
        waitNotice.map { WelcomeNotice(kind: .teamLibraryWait, severity: $0.severity, message: $0.title, detail: $0.detail) }
    }

    private var waitYields: Bool {
        teamLibrary.waits.first?.reason.yieldsToOthers ?? false
    }

    private var waitNotice: TeamLibraryWaitPresentation? {
        teamLibrary.waits.first.map { TeamLibraryWaitPresentation($0) }
    }

    private var teamLibraryPublishNotice: WelcomeNotice? {
        teamLibraryPublish.message.map {
            WelcomeNotice(kind: .teamLibraryPublish, severity: .info, message: $0.title, detail: $0.text)
        }
    }

    private var damagedStore: WelcomeNotice? {
        damagedStores.entries.first.map {
            WelcomeNotice(kind: .damagedStore, severity: .warning, message: $0.title, detail: $0.detail)
        }
    }

    // Only what loses nothing by going away: the update line and a store already replaced.
    private func dismissal(for notice: WelcomeNotice) -> (() -> Void)? {
        switch notice.kind {
        case .whatsNew:
            return { showsWhatsNew = false }
        case .teamLibraryPublish:
            return { teamLibraryPublish.message = nil }
        case .damagedStore:
            guard let entry = damagedStores.entries.first else { return nil }
            return { damagedStores.dismiss(entry) }
        default:
            return nil
        }
    }

    // Only a plan that needs the person; a free account signs in from Settings > Account.
    private var licenseNotice: LicenseNotice? {
        guard let line = LicensePresentation.welcomeLine(state: featureAccess.state, now: Date()),
              line.action != .signIn else { return nil }
        return line
    }

    private var license: WelcomeNotice? {
        licenseNotice.map { WelcomeNotice(kind: .license, severity: .warning, message: $0.title, detail: $0.message) }
    }

    private var sync: WelcomeNotice? {
        let presentation = SyncStatusPresentation(status: syncCoordinator.syncStatus)
        guard presentation.showsOnWelcome else { return nil }
        return WelcomeNotice(kind: .sync, severity: .warning, message: presentation.title, detail: presentation.message)
    }

    private var syncKeys: WelcomeNotice? {
        SyncPaneLayout.keyBlocker(engine: moves.engineStatus, keys: moves.keyState).map {
            WelcomeNotice(kind: .syncKeys, severity: .warning, message: $0.title, detail: $0.detail)
        }
    }

    private var conflictsNotice: WelcomeNotice? {
        guard !conflicts.conflicts.isEmpty else { return nil }
        return WelcomeNotice(
            kind: .conflicts,
            severity: .warning,
            message: TeamLibrarySyncDescription.waitingConflicts(conflicts.conflicts.count),
            detail: String(localized: "You and a teammate changed the same Team Library items.")
        )
    }

    private var approvalsNotice: WelcomeNotice? {
        guard approvals.waiting > 0 else { return nil }
        return WelcomeNotice(
            kind: .approvals,
            severity: .info,
            message: SyncApprovalPresentation.waitingLine(approvals.waiting),
            detail: String(localized: "Review the changes before they apply on this Mac.")
        )
    }

    private var whatsNew: WelcomeNotice? {
        guard showsWhatsNew == true else { return nil }
        return WelcomeNotice(
            kind: .whatsNew,
            severity: .info,
            message: String(format: String(localized: "TablePro was updated to %@."), Bundle.main.appVersion),
            detail: nil
        )
    }

    private func actions(for notice: WelcomeNotice) -> [PaneAction] {
        switch notice.kind {
        case .license:
            return [PaneAction(String(localized: "Open Account Settings"), identifier: "welcome-notice-license") {
                if let action = licenseNotice?.action {
                    action.perform(referrer: .welcome)
                } else {
                    WindowOpener.shared.openSettings(tab: .account)
                }
            }]
        case .sync, .syncKeys:
            return [PaneAction(String(localized: "Open Sync Settings"), identifier: "welcome-notice-sync") {
                WindowOpener.shared.openSettings(tab: .sync)
            }]
        case .teamLibrarySync:
            return [PaneAction(String(localized: "Try Again"), identifier: "welcome-notice-team-library-sync") {
                Task { await TeamLibrary.shared.sync() }
            }]
        case .teamLibraryWait:
            guard let action = waitNotice?.action else { return [] }
            return [PaneAction(action.title, identifier: "welcome-notice-team-library-wait") { action.perform() }]
        case .conflicts:
            return [PaneAction(String(localized: "Resolve…"), identifier: "welcome-notice-conflicts", perform: resolveConflicts)]
        case .approvals:
            return [PaneAction(String(localized: "Review…"), identifier: "welcome-notice-approvals") {
                reviewsApprovals = true
            }]
        case .whatsNew:
            return [PaneAction(String(localized: "What's New"), identifier: "welcome-notice-whats-new") {
                NSApp.sendAction(#selector(AppDelegate.openChangelog(_:)), to: nil, from: nil)
            }]
        case .damagedStore:
            guard let entry = damagedStores.entries.first else { return [] }
            return [PaneAction(String(localized: "Show in Finder"), identifier: "welcome-notice-damaged-store") {
                damagedStores.showInFinder(entry)
            }]
        case .teamLibraryPublish:
            return []
        }
    }

    private func recordAppVersion() {
        guard showsWhatsNew == nil else { return }
        showsWhatsNew = WhatsNewNotice(bundle: .main, defaults: AppStorageEnvironment.shared.defaults).recordLaunch()
    }
}
