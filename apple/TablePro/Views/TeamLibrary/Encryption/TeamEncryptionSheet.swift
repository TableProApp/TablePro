//
//  TeamEncryptionSheet.swift
//  TablePro
//

import SwiftUI

// Turning on a team's encryption (core ADR 0152): the check, who loses the library, the progress and the items the
// owner decides about. Closing it stops nothing.
internal struct TeamEncryptionSheet: View {
    @ObservedObject var model: TeamEncryptionModel
    var openSeats: (() -> Void)?

    @Environment(\.dismiss) private var dismiss
    @State private var asksToDiscard = false
    @State private var showsConflicts = false
    @State private var removal: TeamItemToDecide?

    var body: some View {
        AccountKeysSheetLayout(title: title, message: nil, identifier: "team-encryption-sheet") {
            VStack(alignment: .leading, spacing: 14) {
                content
            }
        } auxiliary: {
            auxiliary
        } actions: {
            actions
        }
        .task { await model.prepareSheet() }
        .sheet(isPresented: $showsConflicts, onDismiss: { Task { await model.runCheck() } }) {
            TeamLibraryFieldConflictSheet(model: model.conflicts)
        }
        .errorAlert($model.failure) { $0.presentation }
        .messageAlert(isPresented: $asksToDiscard) { [model] in
            .loss(
                String(localized: "Discard Your Unsent Changes?"),
                message: String(
                    format: String(localized: "These changes never reached the team and are lost: %@."),
                    model.unsentNames.formatted(.list(type: .and))
                ),
                verb: String(localized: "Discard")
            ) {
                Task { await model.apply(.discard) }
            }
        }
        .messageAlert($removal) { [model] item in
            .loss(
                String(format: String(localized: "Remove “%@” for the Whole Team?"), TeamEncryptionText.title(of: item)),
                message: String(localized: "It is deleted from the team library and can't be brought back."),
                verb: String(localized: "Remove")
            ) {
                Task { await model.decide(item, keeps: false) }
            }
        }
    }

    private var title: String {
        switch model.screen {
        case .progress(let progress) where progress?.phase == .done:
            String(format: String(localized: "“%@” Is End-to-End Encrypted"), model.team.name)
        case .progress:
            String(format: String(localized: "Encrypting “%@”"), model.team.name)
        case .checking, .checkFailed, .review:
            String(
                format: model.turnsOnAgain
                    ? String(localized: "Turn On Encryption for “%@” Again")
                    : String(localized: "Turn On Encryption for “%@”"),
                model.team.name
            )
        }
    }

    @ViewBuilder
    private var content: some View {
        switch model.screen {
        case .checking:
            AccountKeysLoadingRow(label: String(localized: "Checking the team"))
        case .checkFailed(let failure):
            NoticeLabel(failure.message, severity: .error)
                .accessibilityIdentifier("team-encryption-check-failed")
        case .review(let check):
            TeamEncryptionReview(model: model, check: check) { fix in
                switch fix {
                case .discard: asksToDiscard = true
                case .resolveConflicts: showsConflicts = true
                case .createKeys, .upload: Task { await model.apply(fix) }
                }
            }
        case .progress(let progress):
            conversion(progress)
        }
    }

    @ViewBuilder
    private func conversion(_ progress: TeamEncryptionProgress?) -> some View {
        if progress?.phase == .done {
            NoticeLabel(
                String(localized: "Only teammates an owner or admin confirmed can open this library."),
                severity: .success
            )
            .accessibilityIdentifier("team-encryption-done")
        } else {
            TeamEncryptionProgressView(progress: progress)
            if model.canPause {
                Text("You can close this. It goes on while TablePro is open, and teammates with access can keep working.")
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("team-encryption-goes-on")
            }
            if let undecided = progress?.undecided, !undecided.isEmpty {
                TeamItemDecisionList(model: model, items: undecided) { removal = $0 }
            }
        }
    }

    @ViewBuilder
    private var auxiliary: some View {
        switch model.screen {
        case .checkFailed(let failure):
            if failure.needsSeat, let openSeats {
                Button(String(localized: "Manage on the Web…"), action: openSeats)
                    .accessibilityIdentifier("team-encryption-seats")
            }
            checkAgain(String(localized: "Try Again"))
        case .review(let check) where !check.blockers.isEmpty || !check.people.isEmpty:
            checkAgain(String(localized: "Check Again"))
        case .progress where model.canPause:
            Button(String(localized: "Pause")) { Task { await model.pause() } }
                .disabled(model.work != nil)
                .accessibilityIdentifier("team-encryption-pause")
        case .progress where model.canFinish:
            Button(String(localized: "Try Again")) { Task { await model.finish() } }
                .disabled(model.work != nil)
                .accessibilityIdentifier("team-encryption-finish")
        case .progress where model.canResume:
            Button(String(localized: "Resume")) { Task { await model.resume() } }
                .disabled(model.work != nil)
                .accessibilityIdentifier("team-encryption-resume")
        case .checking, .review, .progress:
            EmptyView()
        }
        if model.work == .turningOn {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Turning on encryption"))
        }
    }

    private func checkAgain(_ title: String) -> some View {
        HStack(spacing: 8) {
            Button(title) { Task { await model.runCheck() } }
                .disabled(model.isChecking || model.work != nil)
                .accessibilityIdentifier("team-encryption-check-again")
            if model.isChecking {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Checking the team"))
            }
        }
    }

    @ViewBuilder
    private var actions: some View {
        if case .review(let check) = model.screen {
            let keys = Self.turnOnKeys(for: check)
            Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                .keyboardShortcut(for: keys.cancel)
                .accessibilityIdentifier("team-encryption-cancel")
            Button(Self.turnOnTitle(for: check, again: model.turnsOnAgain)) { Task { await model.turnOn() } }
                .keyboardShortcut(for: keys.primary)
                .disabled(!check.blockers.isEmpty || model.isChecking || model.work != nil)
                .accessibilityIdentifier("team-encryption-confirm")
        } else {
            Button(model.screen == .checking ? String(localized: "Cancel") : String(localized: "Close")) { dismiss() }
                .keyboardShortcut(model.screen == .checking ? .cancelAction : .defaultAction)
                .accessibilityIdentifier("team-encryption-close")
        }
    }

    // Return never takes the library from the people listed.
    static func turnOnKeys(for check: TeamEncryptionCheck) -> DialogFooterKeys {
        DialogFooterKeys(primaryTakesReturn: check.people.isEmpty)
    }

    static func turnOnTitle(for check: TeamEncryptionCheck, again: Bool) -> String {
        guard check.people.isEmpty else { return String(localized: "Turn On Anyway") }
        return again ? String(localized: "Turn On Again") : String(localized: "Turn On")
    }
}

private struct TeamEncryptionReview: View {
    @ObservedObject var model: TeamEncryptionModel
    let check: TeamEncryptionCheck
    let onFix: (TeamEncryptionFix) -> Void

    private var hasDetails: Bool {
        !check.blockers.isEmpty || !check.people.isEmpty || check.isSoleHolder
    }

    var body: some View {
        if model.turnsOnAgain {
            NoticeLabel(String(localized: """
                The server says this team is no longer encrypted. That happens after it was restored from a backup. If there was no \
                restore, ask your server's admin before you go on.
                """))
                .accessibilityIdentifier("team-encryption-after-restore")
        }

        if model.checkWasOutdated {
            NoticeLabel(String(localized: "Something changed since the last check, so encryption isn't on yet. Look again."))
                .accessibilityIdentifier("team-encryption-outdated")
        }

        VStack(alignment: .leading, spacing: 6) {
            Text("""
                Your team's connections, folders and queries are encrypted on this Mac. Only teammates an owner or admin confirmed can \
                open them, and the web portal no longer shows them. You can't turn this off again.
                """)
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: TeamEncryptionText.itemsToEncrypt(check.itemCount))
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("team-encryption-item-count")
        }

        if hasDetails {
            Form {
                if !check.blockers.isEmpty {
                    Section(String(localized: "Fix First")) {
                        ForEach(model.blockers) { blocker in
                            blockerRow(blocker)
                        }
                    }
                }

                if !check.people.isEmpty {
                    Section {
                        ForEach(check.people) { person in
                            personRow(person)
                        }
                    } header: {
                        Text("Who Loses This Library")
                    } footer: {
                        FormFooter {
                            VStack(alignment: .leading, spacing: 4) {
                                Text("They can't open it until this is fixed. Turn On Anyway goes on without them.")
                                Text("They get an email when encryption starts, if your server sends mail.")
                            }
                        }
                    }
                }

                if check.isSoleHolder {
                    Section {
                        NoticeLabel(
                            String(localized: "Only you hold the team key. Confirm a second admin, or the library is lost if you lose your keys."),
                            severity: .info
                        )
                        .accessibilityIdentifier("team-encryption-sole-holder")
                    }
                }
            }
            .formStyle(.grouped)
            // A grouped Form answers any proposal with the whole height, so it alone is capped (#2930).
            .frame(minHeight: 120, maxHeight: 320)
        }
    }

    private func blockerRow(_ blocker: TeamEncryptionBlockerLine) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            NoticeLabel(blocker.text)
            Spacer(minLength: 12)
            ForEach(blocker.fixes) { fix in
                Button(fix.title) { onFix(fix) }
                    .fixedSize()
                    .disabled(model.work != nil || model.isChecking)
                    .accessibilityIdentifier(fix.identifier)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team-encryption-blocker-\(blocker.id)")
    }

    private func personRow(_ person: TeamEncryptionCheck.Person) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: model.name(of: person))
            if let email = person.email, email != model.name(of: person) {
                Text(verbatim: email)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            ForEach(Array(person.reasons.enumerated()), id: \.offset) { _, reason in
                Text(verbatim: TeamEncryptionText.reason(reason))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            ForEach(Array(person.devices.enumerated()), id: \.offset) { _, device in
                Text(verbatim: TeamEncryptionText.device(device))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("team-encryption-person-\(person.account)")
    }
}
