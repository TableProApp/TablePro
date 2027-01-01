//
//  TeamLibrarySyncStatusView.swift
//  TablePro
//

import SwiftUI

// The trailing part of a "Team Library" header: a spinner while it syncs, a warning when the last sync failed, the
// edits not uploaded yet, and a button that opens the conflicts a publish left.
internal struct TeamLibrarySyncStatusView: View {
    @ObservedObject var library: TeamLibrary
    @ObservedObject var conflicts: TeamLibraryConflictsModel
    let resolveConflicts: () -> Void

    var body: some View {
        TeamLibrarySyncStatusContent(
            status: library.status,
            conflictCount: conflicts.conflicts.count,
            resolveConflicts: resolveConflicts,
            notUploadedCount: library.notUploadedCount,
            lostCount: library.lostCount
        )
    }
}

internal struct TeamLibrarySyncStatusContent: View {
    let status: TeamLibrarySyncStatus
    let conflictCount: Int
    let resolveConflicts: () -> Void
    var notUploadedCount = 0
    var lostCount = 0

    var body: some View {
        HStack(spacing: 6) {
            switch status {
            case .syncing:
                ProgressView()
                    .controlSize(.mini)
                    .accessibilityLabel(Text("Syncing the team library"))
                    .accessibilityIdentifier("team-library-status-syncing")
            // The header says View Only, and nothing failed.
            case .failed(.licenseExpired):
                EmptyView()
            case .failed(let failure):
                Image(systemName: "exclamationmark.arrow.triangle.2.circlepath")
                    .foregroundStyle(.secondary)
                    .help(TeamLibrarySyncDescription.failure(failure))
                    .accessibilityLabel(Text(TeamLibrarySyncDescription.failure(failure)))
                    .accessibilityIdentifier("team-library-status-failed")
            case .idle, .synced:
                EmptyView()
            }
            if notUploadedCount > 0 {
                Label(TeamLibrarySyncDescription.notUploaded(notUploadedCount), systemImage: "icloud.slash")
                    .labelStyle(.titleAndIcon)
                    .foregroundStyle(.secondary)
                    .help(TeamLibrarySyncDescription.notUploadedHelp(notUploadedCount, lost: lostCount))
                    .accessibilityIdentifier("team-library-not-uploaded")
            }
            if conflictCount > 0 {
                Button(action: resolveConflicts) {
                    Label {
                        Text(TeamLibrarySyncDescription.conflicts(conflictCount))
                    } icon: {
                        Image(systemName: "exclamationmark.triangle.fill")
                            .foregroundStyle(NoticeSeverity.warning.tint)
                    }
                    .labelStyle(.titleAndIcon)
                }
                .buttonStyle(.borderless)
                .controlSize(.small)
                .help(String(localized: "Choose which version the team library keeps"))
                .accessibilityIdentifier("team-library-resolve-conflicts")
            }
        }
        .font(.caption)
    }
}

internal enum TeamLibrarySyncDescription {
    static func conflicts(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 Conflict")
            : String(format: String(localized: "%d Conflicts"), count)
    }

    // The Sync pane's status and the Welcome window, beside the changes that wait for approval. Two keys rather than
    // inflection markup, which reads verbatim when a catalog lacks it.
    static func waitingConflicts(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 Team Library conflict")
            : String(format: String(localized: "%lld Team Library conflicts"), Int64(count))
    }

    static func notUploaded(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 Not Uploaded")
            : String(format: String(localized: "%d Not Uploaded"), count)
    }

    static func notUploadedHelp(_ count: Int, lost: Int) -> String {
        let kept = String(localized: "Kept on this Mac and uploaded when the team library takes them. Signing out asks first.")
        guard lost > 0 else { return kept }
        let place = String(localized: """
            Changes to a team or vault you no longer have access to can't be uploaded. Find them in Settings > Account > Teams.
            """)
        return lost < count ? kept + " " + place : place
    }

    static func failure(_ failure: TeamLibraryFailure) -> String {
        switch failure {
        case .offline, .rateLimited, .server:
            return String(format: String(localized: "%@ TablePro tries again shortly."), TeamLibraryPublishing.failureText(failure))
        case .signedOut, .licenseKeySignIn, .unreadable, .writeForbidden, .licenseExpired, .refused, .deletePending,
             .stateUnreadable, .encryptionOff, .noTeamKey, .noVaultKey, .keysNotCreated, .notConfirmed, .approvalNeeded, .rotationDue,
             .keyStopped, .keyEnded, .updateNeeded, .itemUnreadable, .sealingUndone, .serverTooOld, .unavailable:
            return TeamLibraryPublishing.failureText(failure)
        }
    }

    // Short enough for a sidebar, where the button leaves the title little room.
    static var failureTitle: String {
        String(localized: "Couldn't Sync", comment: "Title over the reason the team library's last sync failed")
    }

    static var viewOnly: String {
        String(localized: "View Only", comment: "Beside a vault's name once the plan ended")
    }

    static var pausedNote: String {
        String(localized: """
            The team's plan or the server's license no longer covers changes. You can still open and run everything here. Changes that \
            weren't sent stay on this Mac until it's renewed.
            """)
    }

    // The header's tooltip, so the time of the last sync is a hover away without taking room in the sidebar.
    static func help(for status: TeamLibrarySyncStatus, now: Date = Date()) -> String? {
        switch status {
        case .idle:
            return nil
        case .syncing:
            return String(localized: "Syncing the team library…")
        case .synced(let date):
            let elapsed = date.formatted(.relative(presentation: .named, unitsStyle: .wide))
            return String(format: String(localized: "Team library updated %@"), elapsed)
        case .failed(.licenseExpired):
            return pausedNote
        case .failed(let failure):
            return Self.failure(failure)
        }
    }
}

// The "Team Library" section header of the welcome window and the Favorites sidebar.
internal struct TeamLibraryHeader: View {
    let title: String
    let font: Font
    // The vault's, or nil for the one list of a library with no second vault.
    let scopeID: String?
    let systemImage: String?
    let note: String?
    let showsStatus: Bool
    let resolveConflicts: () -> Void
    @ObservedObject private var library = TeamLibrary.shared

    init(
        title: String,
        font: Font,
        scopeID: String? = nil,
        systemImage: String? = nil,
        note: String? = nil,
        showsStatus: Bool = true,
        resolveConflicts: @escaping () -> Void
    ) {
        self.title = title
        self.font = font
        self.scopeID = scopeID
        self.systemImage = systemImage
        self.note = note
        self.showsStatus = showsStatus
        self.resolveConflicts = resolveConflicts
    }

    var body: some View {
        HStack(spacing: 6) {
            if let systemImage {
                Image(systemName: systemImage)
                    .font(font)
                    .foregroundStyle(.secondary)
                    .accessibilityHidden(true)
            }
            Text(title)
                .font(font)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            if let note = library.isViewOnly(scopeID) ? TeamLibrarySyncDescription.viewOnly : note {
                Text(note)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .layoutPriority(-1)
            }
            Spacer(minLength: 4)
            if showsStatus {
                TeamLibrarySyncStatusView(library: library, conflicts: library.conflicts, resolveConflicts: resolveConflicts)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .help(showsStatus ? TeamLibrarySyncDescription.help(for: library.status) ?? "" : title)
    }
}

// A failed sync over the saved queries, with its message and a way to run it again.
internal struct TeamLibraryFailureNoticeBar: View {
    @ObservedObject private var library = TeamLibrary.shared

    var body: some View {
        if library.status == .failed(.licenseExpired) {
            NoticeBar(
                severity: .info,
                message: TeamLibrarySyncDescription.viewOnly,
                detail: TeamLibrarySyncDescription.pausedNote,
                detailLineLimit: 8
            )
            .accessibilityIdentifier("team-library-view-only")
        } else if case .failed(let failure) = library.status {
            NoticeBar(
                severity: .warning,
                message: TeamLibrarySyncDescription.failureTitle,
                detail: TeamLibrarySyncDescription.failure(failure),
                actions: [
                    PaneAction(String(localized: "Try Again"), identifier: "team-library-sync-retry") {
                        Task { await TeamLibrary.shared.sync() }
                    }
                ],
                detailLineLimit: 6
            )
            .accessibilityIdentifier("team-library-sync-failed")
        }
    }
}

// The last publish's note over the saved queries, where a note has room; the header rows have a fixed height.
internal struct TeamLibraryPublishNoticeBar: View {
    @ObservedObject private var notice = TeamLibraryPublishNotice.shared

    var body: some View {
        if let message = notice.message {
            NoticeBar(
                severity: .info,
                message: message.title,
                detail: message.text,
                detailLineLimit: 10,
                onDismiss: { notice.message = nil }
            )
            .accessibilityIdentifier("team-library-publish-notice")
        }
    }
}
