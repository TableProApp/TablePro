//
//  TeamEncryptionSection.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// A team's encryption on its page in Settings > Account > Teams. Empty until the core has read the team's state.
internal struct TeamEncryptionSection: View {
    @ObservedObject var model: TeamEncryptionModel

    var body: some View {
        if let state = model.status.state {
            Section(String(localized: "Encryption")) {
                stateRow(state)
                if state == .sealing, model.isOwner {
                    conversion
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("team-encryption-section")
        }

        if model.isOwner, model.status.unreadableItems > 0 {
            unreadableItems
        }

        if !model.itemsToSendAgain.isEmpty {
            TeamSendAgainSection(model: model)
        }
    }

    private func stateRow(_ state: TeamEncryptionState) -> some View {
        let line = TeamEncryptionText.line(for: model.status, state: state, isOwner: model.isOwner)
        return HStack(alignment: .firstTextBaseline, spacing: 12) {
            AccountKeysStatusRow(
                symbol: line.symbol,
                tint: line.isWarning ? NoticeSeverity.warning.tint : .secondary,
                title: line.title,
                message: line.message
            )
            .accessibilityIdentifier("team-encryption-state")

            Spacer(minLength: 12)

            if model.canTurnOn {
                Button(model.turnsOnAgain ? String(localized: "Turn On Again…") : String(localized: "Turn On…")) {
                    model.openSheet()
                }
                .fixedSize()
                .accessibilityLabel(Text(model.turnsOnAgain
                    ? String(localized: "Turn on encryption again")
                    : String(localized: "Turn on encryption")))
                .accessibilityIdentifier("team-encryption-turn-on")
            } else if model.canFinish, model.status.hasItemsInTheClear {
                Button(String(localized: "Try Again")) { Task { await model.finish() } }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text("Try to finish encryption again"))
                    .accessibilityIdentifier("team-encryption-section-finish")
            }
        }
    }

    private var conversion: some View {
        VStack(alignment: .leading, spacing: 8) {
            TeamEncryptionProgressView(progress: model.progress)

            HStack {
                Spacer()
                if model.canResume {
                    Button(String(localized: "Resume")) { Task { await model.resume() } }
                        .disabled(model.work != nil)
                        .accessibilityLabel(Text("Resume encryption"))
                        .accessibilityIdentifier("team-encryption-section-resume")
                }
                Button(String(localized: "Show Progress…")) { model.openSheet() }
                    .accessibilityIdentifier("team-encryption-show-progress")
            }
        }
    }

    private var unreadableItems: some View {
        Section {
            HStack(alignment: .firstTextBaseline, spacing: 12) {
                NoticeLabel(unreadableText)
                Spacer(minLength: 12)
                Button(String(localized: "Remove…"), role: .destructive) { model.asksToRemoveUnreadable = true }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text("Remove the items no one can open"))
                    .accessibilityIdentifier("team-encryption-remove-unreadable")
            }
        }
    }

    private var unreadableText: String {
        model.status.unreadableItems == 1
            ? String(localized: "No one can open 1 item in this library. Its key is gone.")
            : String(
                format: String(localized: "No one can open %lld items in this library. Their key is gone."),
                Int64(model.status.unreadableItems)
            )
    }
}

// The bar and what it waits for, the same on the page and in the sheet.
internal struct TeamEncryptionProgressView: View {
    let progress: TeamEncryptionProgress?

    var body: some View {
        if let progress {
            VStack(alignment: .leading, spacing: 6) {
                if case .failed = progress.phase {
                    NoticeLabel(TeamEncryptionText.phase(progress.phase), severity: .error)
                } else {
                    Text(verbatim: TeamEncryptionText.phase(progress.phase))
                }
                if progress.total > 0 {
                    ProgressView(value: Double(min(progress.done, progress.total)), total: Double(progress.total))
                        .accessibilityLabel(Text("Encrypting this library"))
                        .accessibilityValue(Text(verbatim: TeamEncryptionText.progress(progress)))
                        .accessibilityIdentifier("team-encryption-progress")
                    Text(verbatim: TeamEncryptionText.progress(progress))
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .accessibilityHidden(true)
                } else if progress.phase == .converting {
                    ProgressView()
                        .progressViewStyle(.linear)
                        .accessibilityLabel(Text("Encrypting this library"))
                }
            }
        } else {
            AccountKeysLoadingRow(label: String(localized: "Reading how far it is"))
        }
    }
}

private struct TeamSendAgainSection: View {
    @ObservedObject var model: TeamEncryptionModel

    var body: some View {
        Section {
            ForEach(model.itemsToSendAgain) { item in
                SettingsRecordRow(
                    title: item.name ?? String(localized: "Untitled"),
                    subtitle: TeamEncryptionText.kindName(item.kind)
                ) {
                    Button(String(localized: "Send Again")) { Task { await model.sendAgain([item]) } }
                        .fixedSize()
                        .disabled(model.work != nil)
                        .accessibilityLabel(Text(String(
                            format: String(localized: "Send %@ again"),
                            TeamEncryptionText.name(of: item)
                        )))
                        .accessibilityIdentifier("team-encryption-send-again-\(item.id)")
                }
            }

            if model.itemsToSendAgain.count > 1 {
                HStack {
                    Spacer()
                    Button(String(localized: "Send All Again")) { Task { await model.sendAgain(model.itemsToSendAgain) } }
                        .disabled(model.work != nil)
                        .accessibilityIdentifier("team-encryption-send-all-again")
                }
            }
        } header: {
            Text("Missing on the Server")
        } footer: {
            FormFooter {
                Text("The server lost these items or has older copies, as after a restore. Sending one again shares this Mac's copy with the team.")
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team-encryption-send-again")
    }
}

// The team page's sheet and questions, apart from the page's own.
internal struct TeamEncryptionPresentations: ViewModifier {
    @ObservedObject var model: TeamEncryptionModel
    // The web portal's page for this team's seats.
    let openSeats: (() -> Void)?

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $model.presentsSheet) {
                TeamEncryptionSheet(model: model, openSeats: openSeats)
            }
            // The sheet shows its own failures while it is open.
            .errorAlert(Binding(
                get: { model.presentsSheet ? nil : model.failure },
                set: { model.failure = $0 }
            )) { $0.presentation }
            .messageAlert(isPresented: $model.asksToRemoveUnreadable) { [model] in
                .loss(
                    String(localized: "Remove the Items No One Can Open?"),
                    message: String(localized: "They are removed for the whole team. If a teammate still has the old key, ask them first."),
                    verb: String(localized: "Remove")
                ) {
                    Task { await model.removeUnreadable() }
                }
            }
    }
}
