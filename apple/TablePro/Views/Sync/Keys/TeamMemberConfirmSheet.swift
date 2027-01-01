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
    var onMatch: @MainActor () async -> Void = {}

    // Comparing words is a check by eye, so Return never confirms it (HIG Alerts: no default where people should read).
    internal static let confirmKeys = DialogFooterKeys(primaryTakesReturn: false)

    @Environment(\.dismiss) private var dismiss
    @State private var words: TeamFingerprintLoad = .loading
    @State private var codeCheck: TeamCodeComparison?
    @State private var lastPhoto: TeamCodeComparison?
    @State private var isReadingCode = false
    @State private var showsMismatch = false

    var body: some View {
        AccountKeysSheetLayout(
            title: comparesAgain
                ? String(format: String(localized: "Compare Words with %@"), member.displayName)
                : String(format: String(localized: "Confirm %@"), member.displayName),
            message: nil,
            identifier: "team-member-confirm-sheet"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                if let absence = member.absence {
                    NoticeLabel(TeamKeysPresentation.absenceText(member.displayName, from: absence), severity: .info)
                        .accessibilityIdentifier("team-member-confirm-absent")
                }

                if comparesAgain {
                    NoticeLabel(TeamKeysPresentation.differedText(member))
                        .accessibilityIdentifier("team-member-confirm-differed")
                }

                if let before = shown?.comparedAs {
                    NoticeLabel(TeamKeysPresentation.renamedText(from: before, to: member.shownAs))
                        .accessibilityIdentifier("team-member-confirm-renamed")
                }

                Text(TeamKeysPresentation.compareInstructions(member, page: model.team.pageName))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                if opensLibrary, model.sharesKey(with: member) {
                    NoticeLabel(model.team.vaultOf == nil
                        ? String(localized: "Once confirmed, they can open this team's whole library, passwords included.")
                        : String(format: String(localized: "Once confirmed, they can open everything in “%@”, passwords included."), model.team.name))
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
            Button(model.sharesKey(with: member) ? String(localized: "Confirm") : String(localized: "Words Match")) {
                guard let shown else { return }
                Task {
                    if await model.confirm(member, shown: shown) {
                        await onMatch()
                        dismiss()
                    }
                }
            }
            .keyboardShortcut(for: Self.confirmKeys.primary)
            .disabled(!canConfirm)
        }
        .task { await loadWords() }
        .messageAlert(isPresented: $showsMismatch) {
            let content = AlertContent(
                title: TeamKeysPresentation.mismatchTitle(member),
                message: TeamKeysPresentation.mismatchText(member),
                kind: .acknowledge(String(localized: "Close"))
            )
            return .answered(content) { _ in dismiss() }
        }
    }

    @ViewBuilder
    private var codeCheckLabel: some View {
        if let codeCheck {
            NoticeLabel(text(of: codeCheck), severity: Self.severity(of: codeCheck))
            if let lastPhoto, lastPhoto != codeCheck {
                NoticeLabel(
                    lastPhoto == .unreadable
                        ? String(localized: "The last photo had no TablePro code in it.")
                        : text(of: lastPhoto),
                    severity: .info
                )
            }
        }
    }

    private func text(of comparison: TeamCodeComparison) -> String {
        TeamKeysPresentation.codeText(comparison, of: member, in: model.snapshot)
    }

    private static func severity(of comparison: TeamCodeComparison) -> NoticeSeverity {
        switch comparison {
        case .matches: .success
        case .differs: .error
        case .own, .someoneElse, .unreadable: .warning
        }
    }

    private var comparesAgain: Bool {
        member.status == .wordsDiffer
    }

    private var shown: FingerprintInfo? {
        if case .loaded(let fingerprint) = words { return fingerprint }
        return nil
    }

    private func reportMismatch() {
        guard let shown else { return }
        Task {
            if await model.wordsDiffer(member.account, shown: shown) { showsMismatch = true }
        }
    }

    // A code still being read may yet differ, so Confirm waits for its answer.
    private var canConfirm: Bool {
        shown != nil && !isReadingCode && codeCheck?.allowsConfirming != false && model.work == nil
    }

    private func loadWords() async {
        guard shown == nil else { return }
        do {
            let fingerprint = try await model.service.accountFingerprint(account: member.account, shownAs: member.shownAs)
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
        lastPhoto = next
        codeCheck = TeamCodeComparison.settled(after: codeCheck, reading: next)
    }
}
