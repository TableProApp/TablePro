//
//  TeamRestartSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// No holder left (core ADR 0056, Teams): an owner starts the key over with `start` 1 and wraps it to the members it
// confirms, each after a comparison of their words, so nothing is wrapped to someone no person looked at.
internal struct TeamRestartSheet: View {
    @ObservedObject var model: TeamKeysModel
    @ObservedObject var encryption: TeamEncryptionModel
    @StateObject private var selection: TeamRestartSelection

    @Environment(\.dismiss) private var dismiss
    @State private var shownWords: String?

    init(model: TeamKeysModel, encryption: TeamEncryptionModel) {
        self.model = model
        self.encryption = encryption
        _selection = StateObject(wrappedValue: TeamRestartSelection(service: model.service))
    }

    private var candidates: [TeamMemberKeys] {
        model.snapshot.map(TeamKeysPresentation.restartCandidates) ?? []
    }

    private var waitingForKeyChange: [TeamMemberKeys] {
        model.snapshot.map(TeamKeysPresentation.restartWaitsForKeyChange) ?? []
    }

    private var waitingForWords: [TeamMemberKeys] {
        model.snapshot.map(TeamKeysPresentation.restartWaitsForWords) ?? []
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 8) {
                Text("Start the Team Key Over")
                    .font(.title2.bold())
                Text(String(
                    format: String(
                        localized: """
                            No one on %@ holds the current team key, so it can't be passed on. Starting over makes a new key and shares it \
                            with the members you include. Passwords saved under the old key stay readable only where a device still has \
                            that key.
                            """
                    ),
                    model.team.name
                ))
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)

            Divider()

            Form {
                if encryption.restartPreview != .notNeeded {
                    TeamRestartLossSection(encryption: encryption)
                }

                Section {
                    if candidates.isEmpty {
                        Text("No other member has set up their keys yet. You can start over now and confirm them later.")
                            .foregroundStyle(.secondary)
                    }
                    ForEach(candidates) { member in
                        row(member)
                    }
                } footer: {
                    FormFooter {
                        VStack(alignment: .leading, spacing: 4) {
                            if !candidates.isEmpty {
                                Text("Compare each member's words with them. Only those whose words match get the new key.")
                            }
                            if !waitingForKeyChange.isEmpty {
                                Text(String(
                                    format: String(localized: "Left out until you compare their new keys on the team page: %@."),
                                    waitingForKeyChange.map(\.displayName).formatted(.list(type: .and))
                                ))
                            }
                            if !waitingForWords.isEmpty {
                                Text(String(
                                    format: String(localized: "Left out because their words didn't match: %@. Compare again on the team page."),
                                    waitingForWords.map(\.displayName).formatted(.list(type: .and))
                                ))
                            }
                        }
                    }
                }
            }
            .formStyle(.grouped)
            // A grouped Form answers any proposal with the whole height, so it alone is capped (#2930).
            .frame(maxHeight: 360)

            if !changedNames.isEmpty {
                NoticeLabel(String(
                    format: String(localized: "The keys this Mac has for %@ changed since you compared them. Compare their words again."),
                    changedNames.formatted(.list(type: .and))
                ))
                .padding(.horizontal, 20)
                .padding(.top, 12)
            }

            Divider()
                .padding(.top, changedNames.isEmpty ? 0 : 12)

            DialogFooter {
                Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(String(localized: "Start Over"), role: losesItems ? ButtonRole.destructive : nil) {
                    Task { await startOver() }
                }
                .keyboardShortcut(for: DialogFooterKeys(primaryIsDestructive: losesItems).primary)
                .disabled(model.work != nil || !encryption.restartPreview.allowsRestart)
                .accessibilityIdentifier("team-restart-confirm")
            }
            .padding(16)
        }
        .fittedSheet(minWidth: 460, idealWidth: 520)
        .task { await encryption.loadRestartPreview() }
    }

    private var losesItems: Bool {
        guard case .loaded(let loss) = encryption.restartPreview else { return false }
        return loss.losesItems
    }

    private var changedNames: [String] {
        selection.changed.compactMap { account in candidates.first { $0.account == account }?.displayName }
    }

    @ViewBuilder
    private func row(_ member: TeamMemberKeys) -> some View {
        let included = selection.isIncluded(member.account)
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: member.displayName)
                    Text(verbatim: included
                        ? String(localized: "Gets the new key")
                        : TeamKeysPresentation.roleName(member.role))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Spacer(minLength: 8)
                if included {
                    Button(String(localized: "Leave Out")) { selection.exclude(member.account) }
                        .accessibilityLabel(Text(String(format: String(localized: "Leave out %@"), member.displayName)))
                } else {
                    Button(shownWords == member.account ? String(localized: "Hide Words") : String(localized: "Compare Words")) {
                        shownWords = shownWords == member.account ? nil : member.account
                    }
                    .accessibilityLabel(Text(String(format: String(localized: "Compare %@'s words"), member.displayName)))
                }
            }
            if shownWords == member.account, !included {
                VStack(alignment: .leading, spacing: 8) {
                    TeamFingerprintLoadView(load: selection.words[member.account] ?? .loading)
                    if case .loaded(let shown)? = selection.words[member.account] {
                        HStack(spacing: 8) {
                            Button(String(localized: "Words Match")) {
                                selection.wordsMatch(member.account)
                                shownWords = nil
                            }
                            .accessibilityLabel(Text(String(format: String(localized: "%@'s words match"), member.displayName)))
                            Button(String(localized: "Words Don't Match")) {
                                Task {
                                    if await model.wordsDiffer(member, shown: shown) { shownWords = nil }
                                }
                            }
                            .accessibilityLabel(Text(String(format: String(localized: "%@'s words don't match"), member.displayName)))
                        }
                        .disabled(model.work != nil)
                    }
                }
                .padding(.leading, 12)
                .task { await selection.loadWords(member.account) }
            }
        }
    }

    private func startOver() async {
        guard let accounts = await selection.accountsToWrap(in: candidates.map(\.account)) else { return }
        if await model.restart(confirming: accounts) {
            dismiss()
        }
    }
}

// What the team's library loses, before the owner starts over (core ADR 0152, Keys over time).
private struct TeamRestartLossSection: View {
    @ObservedObject var encryption: TeamEncryptionModel

    var body: some View {
        Section {
            switch encryption.restartPreview {
            case .notNeeded:
                EmptyView()
            case .loading:
                AccountKeysLoadingRow(label: String(localized: "Checking what this Mac can restore"))
            case .failed(let message):
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    NoticeLabel(message, severity: .error)
                    Spacer(minLength: 12)
                    Button(String(localized: "Try Again")) { Task { await encryption.loadRestartPreview() } }
                        .fixedSize()
                }
            case .loaded(let loss):
                ForEach(TeamRestartLossText.lines(for: loss)) { line in
                    NoticeLabel(line.text, severity: line.severity)
                }
            }
        } header: {
            Text("The Team's Library")
        } footer: {
            FormFooter {
                Text("If another of your computers has a newer copy, start over there instead.")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team-restart-loss")
    }
}

internal enum TeamRestartLossText {
    struct Line: Equatable, Identifiable {
        let text: String
        let severity: NoticeSeverity

        var id: String { text }
    }

    static func lines(for loss: TeamRestartLoss) -> [Line] {
        guard loss.localItems > 0 else {
            return loss.losesItems
                ? [Line(text: String(localized: "This Mac has no copy of the library, so all of it is lost."), severity: .error)]
                : [Line(text: String(localized: "The library is empty, so nothing is lost."), severity: .info)]
        }
        var lines = [Line(
            text: loss.localItems == 1
                ? String(localized: "This Mac shares its 1 item again under the new key.")
                : String(format: String(localized: "This Mac shares its %lld items again under the new key."), Int64(loss.localItems)),
            severity: .info
        )]
        if loss.newerOnServer > 0 {
            lines.append(Line(
                text: loss.newerOnServer == 1
                    ? String(localized: "1 item changed since this Mac's copy. That change is lost.")
                    : String(
                        format: String(localized: "%lld items changed since this Mac's copies. Those changes are lost."),
                        Int64(loss.newerOnServer)
                    ),
                severity: .warning
            ))
        }
        if loss.onlyOnServer > 0 {
            lines.append(Line(
                text: loss.onlyOnServer == 1
                    ? String(localized: "1 item is only on the server, and no one can open it. You can remove it afterwards.")
                    : String(
                        format: String(localized: "%lld items are only on the server, and no one can open them. You can remove them afterwards."),
                        Int64(loss.onlyOnServer)
                    ),
                severity: .warning
            ))
        }
        return lines
    }
}
