//
//  TeamKeyChangeSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// A key-change alert (core ADR 0056, Pins, Any other change): until the person compares or accepts, this Mac wraps
// nothing to the account. Accepting without comparing is allowed and recorded as a first use.
internal struct TeamKeyChangeSheet: View {
    @ObservedObject var model: TeamKeysModel
    let member: TeamMemberKeys
    // The team key opens the team's library, not only its passwords.
    let opensLibrary: Bool
    // Off where a vault's key hangs on the new keys: a server can make those up (core ADR 0163).
    var allowsUncompared = true
    var onMatch: @MainActor () async -> Void = {}

    // Comparing words is a check by eye, so Return never confirms it (HIG Alerts: no default where people should read).
    internal static let wordsMatchKeys = DialogFooterKeys(primaryTakesReturn: false)

    private enum Load: Equatable {
        case loading
        case loaded(KeyChangeInfo)
        case settled
        case failed(String)
    }

    private struct Uncompared {
        let info: KeyChangeInfo
    }

    @Environment(\.dismiss) private var dismiss
    @State private var change: Load = .loading
    @State private var uncompared: Uncompared?

    var body: some View {
        AccountKeysSheetLayout(
            title: String(format: String(localized: "%@'s Keys Changed"), member.displayName),
            message: nil,
            identifier: "team-key-change-sheet"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                content
            }
        } auxiliary: {
            if allowsUncompared, member.absence == nil, case .loaded(let info) = change {
                Button(String(localized: "Accept Without Comparing…")) { uncompared = Uncompared(info: info) }
                    .disabled(model.work != nil)
                    .accessibilityIdentifier("team-key-change-accept-uncompared")
            }
        } actions: {
            if case .loaded(let info) = change {
                Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(for: Self.wordsMatchKeys.cancel)
                Button(String(localized: "Words Match")) { accept(info, compared: true) }
                    .keyboardShortcut(for: Self.wordsMatchKeys.primary)
                    .disabled(model.work != nil)
            } else {
                Button(String(localized: "Close")) { dismiss() }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .task { await load() }
        .messageAlert($uncompared) { pending in
            .loss(
                String(format: String(localized: "Accept %@'s New Keys Without Comparing?"), member.displayName),
                message: TeamKeysPresentation.uncomparedWarning(
                    member,
                    team: model.team.name,
                    sharesKey: model.sharesKey(with: member),
                    opensLibrary: opensLibrary
                ),
                verb: String(localized: "Accept Without Comparing")
            ) {
                accept(pending.info, compared: false)
            }
        }
    }

    @ViewBuilder
    private var content: some View {
        switch change {
        case .loading:
            TeamFingerprintLoadView(load: .loading)
        case .settled:
            Text("This key change was already settled on this Mac.")
                .foregroundStyle(.secondary)
        case .failed(let message):
            NoticeLabel(message, severity: .error)
        case .loaded(let info):
            if let before = info.pinned.comparedAs {
                NoticeLabel(TeamKeysPresentation.renamedText(from: before, to: member.shownAs))
                    .accessibilityIdentifier("team-key-change-renamed")
            }

            if let absence = member.absence {
                NoticeLabel(TeamKeysPresentation.absenceText(member.displayName, from: absence), severity: .info)
                    .accessibilityIdentifier("team-key-change-absent")
            }

            Text(String(
                format: String(
                    localized: """
                        The keys TablePro has for %@ changed. That happens when they reset their keys, and also when someone stands in \
                        for them. Ask them to read their six words and compare them with the new words.
                        """
                ),
                member.displayName
            ))
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)

            GroupBox(String(localized: "New words")) {
                TeamFingerprintWords(words: info.offered.words)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(8)
            }

            GroupBox(String(localized: "Previous words")) {
                TeamFingerprintWords(words: info.pinned.words, prominence: .secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(8)
            }

            if model.sharesKey(with: member) {
                Text(verbatim: sharesKeyNote)
                    .font(.callout)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var sharesKeyNote: String {
        if model.team.vaultOf != nil {
            return String(
                format: String(localized: "Accepting also shares the key of “%@” with their new keys, and that key opens everything in it."),
                model.team.name
            )
        }
        return opensLibrary
            ? String(localized: "Accepting also shares the team key with their new keys, and that key opens the whole library.")
            : String(localized: "Accepting also shares the team key with their new keys.")
    }

    private func load() async {
        guard change == .loading else { return }
        do {
            if let info = try await model.service.accountKeyChange(account: member.account, shownAs: member.shownAs) {
                change = .loaded(info)
            } else {
                change = .settled
            }
        } catch {
            change = .failed(TeamKeysFailureText.message(error) ?? String(localized: "Couldn't load the key change."))
        }
    }

    private func accept(_ info: KeyChangeInfo, compared: Bool) {
        Task {
            if await model.acceptKeyChange(member, offeredIk: info.offeredIk, compared: compared) {
                if compared { await onMatch() }
                dismiss()
            }
        }
    }
}
