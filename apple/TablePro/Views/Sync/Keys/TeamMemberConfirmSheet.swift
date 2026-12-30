//
//  TeamMemberConfirmSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// Confirming a member is an owner's or admin's action, as Bitwarden's Confirm step is (core ADR 0056, Teams): the
// words of the key this Mac pinned for them, compared out of band or by reading their code, then a wrap of the
// current team key version to that key.
internal struct TeamMemberConfirmSheet: View {
    @ObservedObject var model: TeamKeysModel
    let member: TeamMemberKeys
    // The team key opens the team's library, not only its passwords.
    let opensLibrary: Bool

    // Comparing words is a check by eye, so Return never confirms it (HIG Alerts: no default where people should read).
    internal static let confirmKeys = DialogFooterKeys(primaryTakesReturn: false)

    @Environment(\.dismiss) private var dismiss
    @State private var words: TeamFingerprintLoad = .loading
    @State private var codeCheck: TeamCodeComparison?
    @State private var lastPhotoHadNoCode = false
    @State private var isReadingCode = false
    @State private var showsMismatch = false

    var body: some View {
        AccountKeysSheetLayout(
            title: comparesAgain
                ? String(format: String(localized: "Compare %@'s Words Again"), member.displayName)
                : String(format: String(localized: "Confirm %@"), member.displayName),
            message: nil,
            identifier: "team-member-confirm-sheet"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                if comparesAgain {
                    NoticeLabel(String(
                        localized: "Their words didn't match when you compared them, so this Mac shares nothing with them until they do."
                    ))
                    .accessibilityIdentifier("team-member-confirm-differed")
                }

                Text(String(format: instructions, member.displayName, model.team.name))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                if opensLibrary, model.canWrapCurrentVersion {
                    NoticeLabel(String(localized: "Once confirmed, they can open this team's whole library, passwords included."))
                        .accessibilityIdentifier("team-member-confirm-library")
                }

                GroupBox {
                    TeamFingerprintLoadView(load: words)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(8)
                }

                VStack(alignment: .leading, spacing: 8) {
                    Text("In the same room? Take a photo of their code with your iPhone or iPad instead.")
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        TeamContinuityCameraButton(title: String(localized: "Read Their Code")) { image in
                            Task { await read(image) }
                        }
                        .fixedSize()
                        .disabled(isReadingCode)
                        if isReadingCode {
                            ProgressView()
                                .controlSize(.small)
                                .accessibilityLabel(Text("Reading the code"))
                        }
                    }
                    codeCheckLabel
                }
            }
        } auxiliary: {
            Button(String(localized: "Words Don't Match")) { reportMismatch() }
                .disabled(shown == nil || model.work != nil)
        } actions: {
            Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                .keyboardShortcut(for: Self.confirmKeys.cancel)
            Button(model.canWrapCurrentVersion ? String(localized: "Confirm") : String(localized: "Words Match")) {
                guard let shown else { return }
                Task {
                    if await model.confirm(member, shown: shown) { dismiss() }
                }
            }
            .keyboardShortcut(for: Self.confirmKeys.primary)
            .disabled(!canConfirm)
        }
        .task { await loadWords() }
        .messageAlert(isPresented: $showsMismatch) {
            let content = AlertContent(
                title: String(format: String(localized: "Don't Confirm “%@”"), member.displayName),
                // swiftlint:disable:next line_length
                message: String(localized: "This Mac shares nothing with them until their words match. Ask them to check their own words, then compare again. If they still don't match, someone may be standing in for them: tell the person who runs your TablePro server."),
                kind: .acknowledge(String(localized: "Close"))
            )
            return .answered(content) { _ in dismiss() }
        }
    }

    @ViewBuilder
    private var codeCheckLabel: some View {
        switch codeCheck {
        case .matches:
            NoticeLabel(String(localized: "Their code matches. You can confirm them."), severity: .success)
        case .differs:
            NoticeLabel(String(localized: "Their code doesn't match the keys this Mac has for them. Don't confirm them."), severity: .error)
            if lastPhotoHadNoCode {
                NoticeLabel(String(localized: "The last photo had no TablePro code in it."), severity: .info)
            }
        case .unreadable:
            NoticeLabel(String(localized: "No TablePro code was found in the photo. Try again closer to the screen."))
        case nil:
            EmptyView()
        }
    }

    private var comparesAgain: Bool {
        member.status == .wordsDiffer
    }

    private var instructions: String {
        comparesAgain
            ? String(localized: "Ask %@ to check their own words under Settings > Account > Teams > %@ > Show My Words, then compare them with these.")
            : String(localized: "Ask %@ to read the six words under Settings > Account > Teams > %@ > Show My Words. Confirm only if they match these.")
    }

    private var shown: FingerprintInfo? {
        if case .loaded(let fingerprint) = words { return fingerprint }
        return nil
    }

    private func reportMismatch() {
        guard let shown else { return }
        Task {
            if await model.wordsDiffer(member, shown: shown) { showsMismatch = true }
        }
    }

    // A code still being read may yet differ, so Confirm waits for its answer.
    private var canConfirm: Bool {
        shown != nil && !isReadingCode && codeCheck != .differs && model.work == nil
    }

    private func loadWords() async {
        guard shown == nil else { return }
        do {
            let fingerprint = try await model.service.accountFingerprint(account: member.account)
            words = .loaded(fingerprint)
        } catch {
            words = .failed(TeamKeysFailureText.message(error) ?? String(localized: "Couldn't load their words."))
        }
    }

    private func read(_ image: CGImage) async {
        isReadingCode = true
        defer { isReadingCode = false }
        let next: TeamCodeComparison
        if let text = await TeamFingerprintCode.text(in: image) {
            next = await model.compareCode(text, with: member)
        } else {
            next = .unreadable
        }
        lastPhotoHadNoCode = next == .unreadable
        codeCheck = TeamCodeComparison.settled(after: codeCheck, reading: next)
    }
}
