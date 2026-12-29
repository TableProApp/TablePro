import Combine
import os
import SwiftUI
import TableProFFI

// The move to TablePro Sync, or the first upload from a Mac that was off: what goes up and what stays, then the move
// (core ADR 0054, Moving between providers). Nothing goes up before the person confirms here.
struct SyncMoveSheet: View {
    private enum Step: Equatable {
        case loading
        case review(MovePlanInfo)
        case keys(KeyStateInfo)
        case moving
        // The last iCloud pass did not run: the person moves without it, or cancels.
        case withoutICloud(ICloudUnavailable)
        case failed(String)
    }

    @Environment(\.dismiss) private var dismiss
    @ObservedObject var moves: ProviderMoves
    let fromICloud: Bool
    // The sign-in the sheet opened under. Another sign-in, or a sign-out, closes it with its key sheets.
    let session: String?

    @State private var step: Step = .loading
    @State private var plan: MovePlanInfo?
    // Set Up Recovery Key or Approve This Mac, shown in place of the move as a step of this sheet (HIG Sheets).
    @State private var keysSheet: SyncMoveKeysStep?
    // Why the move goes on without its last iCloud pass, once the sheet said so; nil while the pass is to run.
    @State private var skipsLastICloudPass: ICloudUnavailable?
    @State private var isSigningIn = false

    private static let logger = Logger(subsystem: "com.TablePro", category: "SyncMoveSheet")

    var body: some View {
        VStack(spacing: 0) {
            if let keysStep = keysSheet {
                keysSheetContent(keysStep)
            } else {
                moveContent
            }
        }
        .task {
            await loadPlan()
        }
        .onReceive(AccountServices.shared.events.receive(on: DispatchQueue.main)) { _ in
            // The account's own sign-in over a license key's keeps the session, and the move goes on under it.
            guard FeatureAccess.shared.state.sessionID != session || !FeatureAccess.shared.state.isSignedIn else { return }
            keysSheet = nil
            dismiss()
        }
    }

    private var moveContent: some View {
        DialogScaffold(fromICloud ? String(localized: "Move to TablePro Sync") : String(localized: "Upload to TablePro Sync")) {
            content
        } actions: {
            Button(String(localized: "Cancel"), role: .cancel) {
                dismiss()
            }
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
            .disabled(step == .moving)

            primaryButton
        }
        // Not fittedSheet, as in SignInSheet: it keeps the height it opened at, and the plan arrives after that.
        .frame(width: 480)
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-sync-move-sheet")
    }

    // A finished recovery key or approval step runs the move again (core ADR 0056).
    @ViewBuilder
    private func keysSheetContent(_ keysStep: SyncMoveKeysStep) -> some View {
        switch keysStep {
        case .setUpRecoveryKey:
            AccountRecoveryKeySetupSheet { result in
                keysFinished(SyncMoveKeysNext.after(result))
            }
        case .approveThisMac(let request):
            AccountDeviceApprovalSheet(openRequest: request) { result in
                keysFinished(SyncMoveKeysNext.after(result))
            }
        case .openEncryptionSettings, .signIn, .checkAgain:
            moveContent
        }
    }

    private func keysFinished(_ next: SyncMoveKeysNext) {
        switch next {
        case .move:
            keysSheet = nil
            Task { await move() }
        case .present(let following):
            keysSheet = following
        case .stay:
            keysSheet = nil
        }
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .loading:
            HStack(spacing: 8) {
                ProgressView()
                    .controlSize(.small)
                Text("Checking what this Mac uploads…")
                    .foregroundStyle(.secondary)
            }
        case .review(let plan):
            review(plan)
        case .keys(let state):
            NoticeLabel(Self.keysMessage(state), severity: .info)
        case .moving:
            HStack(spacing: 8) {
                ProgressView()
                    .controlSize(.small)
                Text(fromICloud ? String(localized: "Moving to TablePro Sync…") : String(localized: "Uploading to TablePro Sync…"))
                    .foregroundStyle(.secondary)
            }
        case .withoutICloud(let unavailable):
            withoutICloudNotice(unavailable)
        case .failed(let message):
            NoticeLabel(message, severity: .error)
        }
    }

    private func withoutICloudNotice(_ unavailable: ICloudUnavailable) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            NoticeLabel(unavailable.reason)
            Text(
                """
                This Mac can't sync with iCloud one last time before it moves, so changes made on your other devices \
                since its last sync with iCloud don't come along, and items they deleted since then stay on this Mac. \
                Everything on this Mac moves, and nothing here is lost.
                """
            )
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-sync-move-without-icloud")
    }

    private func review(_ plan: MovePlanInfo) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            // swiftlint:disable:next line_length
            Text("This Mac's data goes up to your TablePro account end-to-end encrypted. The server can't read your connections, saved queries, settings, passwords or query history.")
                .fixedSize(horizontal: false, vertical: true)

            VStack(alignment: .leading, spacing: 6) {
                Text(verbatim: Self.recordsLine(plan.records))
                if plan.secretsToSeal > 0 {
                    Text(verbatim: Self.secretsLine(plan.secretsToSeal))
                }
                if plan.localConnections > 0 {
                    Text(verbatim: Self.localConnectionsLine(plan.localConnections))
                }
                if plan.turnedOff > 0 {
                    Text(verbatim: Self.turnedOffLine(plan.turnedOff))
                }
            }
            .foregroundStyle(.secondary)
            .fixedSize(horizontal: false, vertical: true)

            if let skipsLastICloudPass {
                withoutICloudNotice(skipsLastICloudPass)
            }

            if fromICloud {
                NoticeLabel(
                    String(
                        localized: """
                            This Mac stops syncing with devices still on iCloud. Move each of them to keep them \
                            together. TablePro's data stays in iCloud until you delete it.
                            """
                    )
                )
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-sync-move-plan")
    }

    @ViewBuilder
    private var primaryButton: some View {
        switch step {
        case .keys(let state):
            keysButton(SyncMoveKeysStep.step(for: state) ?? .checkAgain)
        case .withoutICloud(let unavailable):
            Button(String(localized: "Try Again")) {
                Task { await move() }
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("settings-sync-move-try-again")

            Button(String(localized: "Move Anyway")) {
                skipsLastICloudPass = unavailable
                Task { await move() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .accessibilityIdentifier("settings-sync-move-anyway")
        case .failed:
            Button(String(localized: "Try Again")) {
                Task {
                    if plan == nil {
                        await loadPlan()
                    } else {
                        await move()
                    }
                }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
        case .loading, .review, .moving:
            Button(fromICloud ? String(localized: "Move to TablePro Sync") : String(localized: "Upload")) {
                Task { await move() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(plan == nil || step == .moving)
            .accessibilityIdentifier("settings-sync-move-confirm")
        }
    }

    @ViewBuilder
    private func keysButton(_ keysStep: SyncMoveKeysStep) -> some View {
        switch keysStep {
        case .setUpRecoveryKey:
            Button(String(localized: "Set Up Recovery Key…")) {
                keysSheet = .setUpRecoveryKey
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .accessibilityIdentifier("settings-sync-move-set-up-recovery-key")
        case .approveThisMac:
            Button(String(localized: "Approve This Mac…")) {
                keysSheet = keysStep
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .accessibilityIdentifier("settings-sync-move-approve")
        case .openEncryptionSettings:
            Button(String(localized: "Open End-to-End Encryption Settings")) {
                dismiss()
                WindowOpener.shared.openSettings(SettingsLocation(page: .accountEncryption))
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
        case .signIn:
            if isSigningIn {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Signing in"))
            }

            Button(LicenseNoticeAction.renewSignIn.title) {
                Task { await signInAndMove() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(isSigningIn)
            .accessibilityIdentifier("settings-sync-move-sign-in")
        case .checkAgain:
            Button(String(localized: "Check Again")) {
                Task { await move() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
        }
    }

    // The account's own sign-in replaces the license key's, then the move runs again on what it now reads.
    private func signInAndMove() async {
        isSigningIn = true
        let renewed = await AccountSignInRenewal.run()
        isSigningIn = false
        guard renewed else { return }
        await move()
    }

    private func loadPlan() async {
        step = .loading
        do {
            let plan = try await moves.planMoveToService()
            self.plan = plan
            // With iCloud left out here the last pass can never run, so the review says so and its button moves without.
            if fromICloud, skipsLastICloudPass == nil {
                skipsLastICloudPass = moves.iCloudLeftOut
            }
            step = .review(plan)
        } catch {
            Self.logger.error("The move plan failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            step = .failed(ProviderMoves.message(for: error))
        }
    }

    private func move() async {
        step = .moving
        do {
            switch try await moves.moveToService(confirmedUnder: session, withoutICloud: skipsLastICloudPass != nil) {
            case .moved:
                dismiss()
            case .needsKeys(let state):
                step = .keys(state)
            }
        } catch ProviderMoveError.lastICloudPassFailed(let unavailable) {
            step = .withoutICloud(unavailable)
        } catch {
            Self.logger.error("The move to TablePro Sync failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            step = .failed(ProviderMoves.message(for: error))
        }
    }

    // Two keys rather than inflection markup, which reads verbatim when a catalog lacks it.
    private static func recordsLine(_ count: UInt64) -> String {
        count == 1
            ? String(localized: "1 item goes up.")
            : String.localizedStringWithFormat(String(localized: "%lld items go up."), Int64(clamping: count))
    }

    private static func secretsLine(_ count: UInt64) -> String {
        count == 1
            ? String(localized: "1 password is encrypted for TablePro Sync, and this Mac keeps its own copy.")
            : String(
                format: String(localized: "%lld passwords are encrypted for TablePro Sync, and this Mac keeps its own copy of each."),
                Int64(clamping: count)
            )
    }

    private static func localConnectionsLine(_ count: UInt64) -> String {
        count == 1
            ? String(localized: "1 Local only or sample connection stays on this Mac.")
            : String(format: String(localized: "%lld Local only and sample connections stay on this Mac."), Int64(clamping: count))
    }

    private static func turnedOffLine(_ count: UInt64) -> String {
        count == 1
            ? String(localized: "1 item in a category you turned off stays on this Mac.")
            : String.localizedStringWithFormat(String(localized: "%lld items in categories you turned off stay on this Mac."), Int64(clamping: count))
    }

    // Recovery key setup and device approval come before the first upload (core ADR 0055, PersonalSyncProvider).
    private static func keysMessage(_ state: KeyStateInfo) -> String {
        switch state {
        case .needsApproval:
            String(localized: "Approve this Mac from another device signed in to your account, or use your recovery key, then check again.")
        case .locked(.updateNeeded):
            AccountKeysText.lockMessage(.updateNeeded)
        case .locked:
            String(localized: "This Mac can no longer read your account's keys. Approve it again from another device, then check again.")
        case .noDeviceStore:
            String(localized: "This Mac has no place to keep its device keys, so it cannot use TablePro Sync.")
        // Until TablePro Sync first reads the account, this Mac does not know whether it has keys.
        case .unknown:
            String(localized: "TablePro Sync is still reading your account's keys. Check again in a moment.")
        case .notIncluded:
            String(localized: "Your plan doesn't include TablePro Sync.")
        case .interactiveSignInRequired:
            String(localized: "This Mac signed in with a license key. Sign in to your TablePro account to use TablePro Sync. This Mac keeps its data.")
        case .noKeys, .approved:
            String(localized: "Set up a recovery key for your account before this Mac uploads, then check again.")
        }
    }
}
