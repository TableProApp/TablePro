import Combine
import os
import SwiftUI
import TableProFFI

// A state stated at length at the top of the Sync pane: its symbol, a title, what it means and what can be done.
struct SyncNoticeRow<Actions: View>: View {
    let symbolName: String
    let title: String
    let message: String
    var tint: Color = .orange
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label {
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                        .fontWeight(.semibold)
                        .accessibilityAddTraits(.isHeader)

                    Text(message)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            } icon: {
                Image(systemName: symbolName)
                    .font(.title2)
                    .foregroundStyle(tint)
                    .accessibilityHidden(true)
            }

            HStack(spacing: 8) {
                Spacer(minLength: 0)
                actions()
            }
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("settings-sync-notice")
    }
}

// TablePro Sync's own states: an upload that waits for the person, uploads paused past the license's grace, and the
// grace itself.
struct SyncServiceNoticeRow: View {
    let notice: SyncServiceNotice
    let review: () -> Void

    var body: some View {
        switch notice {
        case .awaitsUpload:
            SyncNoticeRow(
                symbolName: "arrow.up.circle",
                title: String(localized: "Your Organization Uses TablePro Sync"),
                message: String(localized: "This Mac starts syncing with TablePro Sync once you review what it uploads."),
                tint: .accentColor
            ) {
                Button(String(localized: "Review Upload…"), action: review)
                    .accessibilityIdentifier("settings-sync-review-upload")
            }
        case .awaitsMove:
            SyncNoticeRow(
                symbolName: "arrow.up.circle",
                title: String(localized: "Your Organization Uses TablePro Sync"),
                message: String(localized: "This Mac moves its data from iCloud to TablePro Sync once you review the move."),
                tint: .accentColor
            ) {
                Button(String(localized: "Review Move…"), action: review)
                    .accessibilityIdentifier("settings-sync-review-move")
            }
        case .awaitsMoveBack:
            SyncNoticeRow(
                symbolName: "arrow.uturn.backward.circle",
                title: String(localized: "Your Organization Uses iCloud"),
                message: String(localized: "This Mac goes back to iCloud once you review what the move deletes there."),
                tint: .accentColor
            ) {
                Button(String(localized: "Review Move Back…"), action: review)
                    .accessibilityIdentifier("settings-sync-review-move-back")
            }
        case .pullOnly(let selfHosted):
            SyncNoticeRow(
                symbolName: "arrow.down.circle",
                title: String(localized: "Uploads Paused"),
                message: selfHosted
                    ? String(localized: "Your server's license has expired. This Mac still downloads changes and keeps its own until your administrator renews it.")
                    : String(localized: "Your plan no longer includes TablePro Sync. This Mac still downloads changes and keeps its own until you renew.")
            ) {
                EmptyView()
            }
        case .grace(let until):
            SyncNoticeRow(
                symbolName: "clock",
                title: String(localized: "Your Server's License Has Expired"),
                message: Self.graceMessage(until),
                tint: .secondary
            ) {
                EmptyView()
            }
        }
    }

    private static func graceMessage(_ until: Date?) -> String {
        guard let until else {
            return String(localized: "Ask your administrator to renew it. TablePro Sync stops taking changes once the grace period ends.")
        }
        return String(
            format: String(localized: "TablePro Sync takes changes until %@. Ask your administrator to renew it."),
            until.formatted(date: .abbreviated, time: .omitted)
        )
    }
}

// A move back to iCloud that stopped short: personal data rests on TablePro Sync until the person resumes the move or
// cancels it (core ADR 0054, Back to iCloud).
struct SyncUnfinishedMoveBackNotice: View {
    @ObservedObject var moves: ProviderMoves
    let resume: () -> Void

    @State private var isCanceling = false
    @State private var problem: String?

    private static let logger = Logger(subsystem: "com.TablePro", category: "SyncUnfinishedMoveBackNotice")

    var body: some View {
        SyncNoticeRow(
            symbolName: "arrow.uturn.backward.circle",
            title: String(localized: "Moving Back to iCloud Didn't Finish"),
            message: problem ?? String(
                localized: "This Mac's data stays on TablePro Sync but doesn't sync until you resume the move or cancel it."
            )
        ) {
            Button(String(localized: "Cancel Move")) {
                Task { await cancel() }
            }
            .disabled(isCanceling)
            .accessibilityIdentifier("settings-sync-cancel-move-back")

            Button(String(localized: "Resume Move…"), action: resume)
                .disabled(isCanceling)
                .accessibilityIdentifier("settings-sync-resume-move-back")
        }
    }

    private func cancel() async {
        isCanceling = true
        problem = nil
        defer { isCanceling = false }
        do {
            try await moves.cancelMoveBack()
        } catch {
            Self.logger.error("The move back was not canceled: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            problem = ProviderMoves.message(for: error)
        }
    }
}

// What the person answers for another account: the plan that names the account, a read of it that failed, and the
// question Start Empty asks when it would lose changes.
@MainActor
final class SyncNewIdentityModel: ObservableObject {
    private static let logger = Logger(subsystem: "com.TablePro", category: "SyncNewIdentityNotice")

    // The prompt's account, which the answer names back; nothing is offered before it is read.
    @Published private(set) var plan: NewIdentityPlanInfo?
    @Published private(set) var readProblem: String?
    @Published private(set) var choiceProblem: String?
    @Published private(set) var isReading = false
    @Published private(set) var isChoosing = false
    // The plan Start Empty asked about, so the answer goes to the account the question was for.
    @Published var pendingStartEmpty: NewIdentityPlanInfo?

    private let moves: ProviderMoves

    init(moves: ProviderMoves) {
        self.moves = moves
    }

    var offersTryAgain: Bool {
        plan == nil && readProblem != nil
    }

    var asksBeforeStartEmpty: Bool {
        (plan?.unsent ?? 0) > 0
    }

    var canChoose: Bool {
        plan != nil && !isChoosing
    }

    var message: String {
        readProblem ?? choiceProblem ?? SyncNewIdentityNotice.message(plan)
    }

    func readPlan() async {
        guard !isReading else { return }
        isReading = true
        defer { isReading = false }
        do {
            plan = try await moves.planNewIdentity()
            readProblem = nil
        } catch {
            // The pane went away while it read, and its next appearance reads again.
            guard !Task.isCancelled else { return }
            Self.logger.error("The plan for the new account did not read: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            // A plan already read still names its account, and the core refuses an answer for another one.
            if plan == nil {
                readProblem = ProviderMoves.message(for: error)
            }
        }
    }

    func tryAgain() async {
        choiceProblem = nil
        await readPlan()
    }

    // Start Empty takes the synced records off this Mac, and changes that never went up are nowhere else.
    func startEmpty() async {
        guard let plan, canChoose else { return }
        guard !asksBeforeStartEmpty else {
            pendingStartEmpty = plan
            return
        }
        await choose(.startEmpty, for: plan)
    }

    func moveMyData() async {
        guard let plan, canChoose else { return }
        await choose(.moveMyData, for: plan)
    }

    func choose(_ choice: NewIdentityChoiceTag, for plan: NewIdentityPlanInfo) async {
        guard !isChoosing else { return }
        isChoosing = true
        defer { isChoosing = false }
        choiceProblem = nil
        do {
            try await moves.chooseForNewIdentity(choice, for: plan)
        } catch {
            Self.logger.error("The choice for the new account failed: \(error.publicLogShape, privacy: .public) \(error.localizedDescription, privacy: .private)")
            choiceProblem = ProviderMoves.message(for: error)
            // An answer for an account that changed meanwhile asks again with the new one.
            self.plan = nil
            await readPlan()
        }
    }
}

// Another Apple Account or TablePro account: nothing goes up to it until the person picks (core ADR 0054, Another account
// or server; 0066, Rules).
struct SyncNewIdentityNotice: View {
    @StateObject private var model: SyncNewIdentityModel

    init(moves: ProviderMoves) {
        _model = StateObject(wrappedValue: SyncNewIdentityModel(moves: moves))
    }

    var body: some View {
        SyncNoticeRow(
            symbolName: "person.crop.circle.badge.questionmark",
            title: String(localized: "Signed In to Another Account"),
            message: model.message
        ) {
            if model.offersTryAgain {
                Button(String(localized: "Try Again")) {
                    Task { await model.tryAgain() }
                }
                .disabled(model.isReading)
                .accessibilityIdentifier("settings-sync-new-identity-try-again")
            } else {
                Button(model.asksBeforeStartEmpty ? String(localized: "Start Empty…") : String(localized: "Start Empty")) {
                    Task { await model.startEmpty() }
                }
                .disabled(!model.canChoose)
                .accessibilityIdentifier("settings-sync-start-empty")

                Button(String(localized: "Move My Data")) {
                    Task { await model.moveMyData() }
                }
                .disabled(!model.canChoose)
                .accessibilityIdentifier("settings-sync-move-my-data")
            }
        }
        .task { await model.readPlan() }
        .alert(
            String(localized: "Start Empty?"),
            isPresented: Binding(
                get: { model.pendingStartEmpty != nil },
                set: { if !$0 { model.pendingStartEmpty = nil } }
            ),
            presenting: model.pendingStartEmpty
        ) { plan in
            Button(String(localized: "Start Empty"), role: .destructive) {
                Task { await model.choose(.startEmpty, for: plan) }
            }
            Button(String(localized: "Cancel"), role: .cancel) {}
        } message: { plan in
            Text(Self.startEmptyMessage(plan))
        }
    }

    static func message(_ plan: NewIdentityPlanInfo?) -> String {
        let choice = String(
            localized: "Move this Mac's data into the account it now syncs with, or start empty with what that account already holds."
        )
        guard let plan, plan.unsent > 0 else { return choice }
        return choice + " " + unsentMessage(plan)
    }

    static func startEmptyMessage(_ plan: NewIdentityPlanInfo) -> String {
        unsentMessage(plan) + " "
            + String(localized: "Starting empty takes your synced data off this Mac, so changes that were never uploaded are lost. This can't be undone.")
    }

    private static func unsentMessage(_ plan: NewIdentityPlanInfo) -> String {
        plan.unsent == 1
            ? String(localized: "1 change here was never uploaded to the earlier account.")
            : String(
                format: String(localized: "%lld changes here were never uploaded to the earlier account."),
                Int64(clamping: plan.unsent)
            )
    }
}
