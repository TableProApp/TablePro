//
//  ResetProposalSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

internal struct ResetProposalSheet: View {
    @StateObject private var proposal: ResetProposalModel
    private let onFinish: () -> Void
    private let copySecret: (String) -> Void = { ClipboardService.shared.writeSecretText($0) }

    @Environment(\.dismiss) private var dismiss

    init(kind: ResetKindTag, service: any ResetKeysService, stepUp: StepUpRetry, onFinish: @escaping () -> Void) {
        _proposal = StateObject(wrappedValue: ResetProposalModel(kind: kind, service: service, stepUp: stepUp))
        self.onFinish = onFinish
    }

    init(proposal: @autoclosure @escaping () -> ResetProposalModel, onFinish: @escaping () -> Void) {
        _proposal = StateObject(wrappedValue: proposal())
        self.onFinish = onFinish
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ZStack(alignment: .topLeading) {
                switch proposal.phase {
                case .explain, .preparing:
                    ResetExplainStep(kind: proposal.kind, teamsWarning: proposal.teamsWarning)
                case .showKey:
                    ResetRecoveryKeyStep(groups: proposal.groups, copySecret: copySecret)
                case .typeBack, .submitting:
                    ResetTypeBackStep(proposal: proposal)
                case .done:
                    ResetProposedStep(proposed: proposal.proposed)
                }
            }
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .padding(20)

            if let failure = proposal.failure {
                NoticeLabel(failure, severity: .error)
                    .padding(.horizontal, 20)
                    .padding(.bottom, 12)
            }

            Divider()

            footer
                .padding(16)
        }
        .fittedSheet(minWidth: 460, idealWidth: 520)
        .interactiveDismissDisabled(proposal.phase == .preparing || proposal.phase == .submitting)
        .task { await proposal.readTeams() }
        .onDisappear {
            Task { await proposal.close() }
        }
    }

    @ViewBuilder
    private var footer: some View {
        switch proposal.phase {
        case .explain, .preparing:
            DialogFooter {
                Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(String(localized: "Continue")) { Task { await proposal.begin() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(proposal.phase == .preparing)
            }
        case .showKey:
            DialogFooter {
                Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button(String(localized: "I Saved It")) { proposal.continueToTypeBack() }
                    .keyboardShortcut(.defaultAction)
            }
        case .typeBack, .submitting:
            DialogFooter {
                Button(String(localized: "Show the Key Again")) { proposal.showKeyAgain() }
                    .disabled(proposal.phase == .submitting)
            } actions: {
                Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(proposal.phase == .submitting)
                Button(String(localized: "Ask for Reset")) { Task { await proposal.submit() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!proposal.canSubmit)
            }
        case .done:
            DialogFooter {
                Button(String(localized: "Done")) {
                    onFinish()
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
        }
    }
}

private struct ResetExplainStep: View {
    let kind: ResetKindTag
    let teamsWarning: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            switch kind {
            case .keepScopeKeys:
                Text("Reset Your Keys")
                    .font(.title2.bold())
                paragraph(String(localized: "Use this when you lost your recovery key and this Mac still has your keys. You get a new recovery key now."))
                paragraph(String(localized: "The reset waits 7 days. Any of your devices, or your old recovery key if you find it, can cancel it in that time."))
                paragraph(String(localized: "Then your other devices sign out and join again from this Mac. Your passwords and query history stay."))
                paragraph(String(localized: "Teammates see that your keys changed. An owner or admin of each team confirms you again before you get its passwords."))
            case .startEmpty:
                Text("Reset Your Keys and Start Empty")
                    .font(.title2.bold())
                NoticeLabel(String(localized: "Use this only when you have no other device and no recovery key."))
                paragraph(String(localized: "You confirm it's you with your passkey first. Then you get a new recovery key."))
                paragraph(String(localized: "The reset waits 7 days. Your other devices, or your recovery key if you find it, can cancel it in that time."))
                paragraph(String(localized: "Then TablePro Sync deletes everything you synced to it, passwords and query history included. Team libraries stay."))
                paragraph(String(localized: "Teammates see that your keys changed. An owner or admin of each team confirms you again before you get its passwords."))
            }
            if let teamsWarning {
                NoticeLabel(teamsWarning, severity: .warning)
            }
        }
    }

    private func paragraph(_ text: String) -> some View {
        Text(verbatim: text)
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}

// R' is shown once (core ADR 0056, The recovery key), in the grid the recovery key sheet shows, with Copy and Print.
private struct ResetRecoveryKeyStep: View {
    let groups: [String]
    let copySecret: (String) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Your New Recovery Key")
                .font(.title2.bold())
            Text("Write it down or save it in your password manager. TablePro shows it only this once, and without it a lost device means another reset.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            AccountRecoveryKeyPanel(groups: groups, copySecret: copySecret)
        }
    }
}

private struct ResetTypeBackStep: View {
    @ObservedObject var proposal: ResetProposalModel

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Check Your Recovery Key")
                .font(.title2.bold())
            Text("Type two of its groups from what you saved, so you know the copy is right.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            // Again before the reset goes up, in case the teams were read after the first step.
            if let teamsWarning = proposal.teamsWarning {
                NoticeLabel(teamsWarning, severity: .warning)
            }
            Form {
                ForEach(Array(proposal.checkedGroups.enumerated()), id: \.offset) { index, group in
                    TextField(String(format: String(localized: "Group %lld"), group), text: typedBinding(index))
                        .font(.body.monospaced())
                        .autocorrectionDisabled()
                        .disabled(proposal.phase == .submitting)
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .frame(height: 110)
            if proposal.phase == .submitting {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityHidden(true)
                    Text("Asking for the reset")
                        .foregroundStyle(.secondary)
                }
                .accessibilityElement(children: .combine)
            }
        }
    }

    private func typedBinding(_ index: Int) -> Binding<String> {
        Binding(
            get: { proposal.typed.indices.contains(index) ? proposal.typed[index] : "" },
            set: { value in
                guard proposal.typed.indices.contains(index) else { return }
                proposal.typed[index] = value
            }
        )
    }
}

private struct ResetProposedStep: View {
    let proposed: PendingResetInfo?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Reset Asked For")
                .font(.title2.bold())
            if let proposed {
                Text(String(
                    format: String(localized: """
                        It can finish on %@, unless one of your devices or your old recovery key cancels it first. Come back to this \
                        Mac then to finish it.
                        """),
                    ResetKeysModel.date(proposed.heldUntilUs).formatted(date: .long, time: .shortened)
                ))
                .fixedSize(horizontal: false, vertical: true)
            }
            Text("Your other devices and the web portal show the reset until then.")
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
