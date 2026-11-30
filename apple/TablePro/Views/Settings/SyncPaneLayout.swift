import Foundation
import TableProFFI
import TableProSyncTransport

// What the Sync pane reads, gathered so the pane's rules are tested without a window.
struct SyncPaneInputs {
    var provider: SyncProviderSetting
    var choices: PersonalSyncChoices
    var iCloudAccess: ProFeatureAccess
    var serviceAccess: ProFeatureAccess
    var iCloudStatus: SyncStatus
    var engine: SyncStatusInfo?
    var serverLicense: AccountServerLicense?
    var offersICloudDataDeletion = false
    // The scopes TablePro Sync read last, with the server's switches.
    var scopes: [ScopeStatusInfo] = []
    // Records whose pulled values wait for the person, on any provider, Team Library's included.
    var waitingApprovals = 0
    // Team Library records this Mac and the team both changed, which wait for the person to keep one side.
    var waitingConflicts = 0
    var iCloudLastSynced: Date?
    // A move back to iCloud stopped short, which waits for the person to resume or cancel it.
    var unfinishedMoveBack = false
}

// A server switch that keeps something off TablePro Sync while this Mac is signed in to it (core ADR 0051, Policies).
enum SyncServerPolicy: Equatable, Hashable {
    // No personal data at all; Team Library and the account's keys go on.
    case personalSyncOff
    case passwordsOff
    case historyOff
}

// Why the organization's profile holds the picker, when it does (core ADR 0055, PersonalSyncProvider).
enum SyncManagedNote: Equatable {
    case forced(SyncProviderSetting)
    case noProvider
}

// A TablePro Sync state that needs words of its own, beyond the status row.
enum SyncServiceNotice: Equatable {
    // The profile requires TablePro Sync, and this Mac stays off until the person reviews its first upload (core ADR
    // 0055, PersonalSyncProvider).
    case awaitsUpload
    // The profile requires TablePro Sync and this Mac's data is on iCloud, which the profile stops: the move from it
    // waits for the person, who reviews what goes up (core ADR 0055, PersonalSyncProvider).
    case awaitsMove
    // The profile requires iCloud and this Mac's data is on TablePro Sync: the move back waits for the person, who
    // confirms what it deletes on iCloud (core ADR 0054, Back to iCloud).
    case awaitsMoveBack
    // Past the license's grace or after a lapse, the service takes key objects only (core ADR 0051, Gates).
    case pullOnly(selfHosted: Bool)
    // A company server's license ended and its grace runs until this date (core ADR 0046).
    case grace(until: Date?)
}

enum SyncServiceStatus: Equatable {
    // The engine has not opened yet, so nothing about this Mac's sync is known.
    case connecting
    case upToDate
    case syncing
    case waiting
    case downloadOnly
    case off
    case unavailable
}

struct SyncPaneLayout: Equatable {
    let options: [SyncProviderSetting]
    let isPickerLocked: Bool
    let managedNote: SyncManagedNote?
    let licenseGate: ProFeature?
    // An iCloud blocker, stated at length in place of the status row.
    let iCloudNotice: SyncNotice?
    let serviceNotice: SyncServiceNotice?
    // Another account or server waits for Move my data or Start empty, on either provider (core ADR 0066).
    let asksNewIdentity: Bool
    // Stated at the top with Resume and Cancel, in place of the service notices.
    let showsUnfinishedMoveBack: Bool
    let showsICloudStatus: Bool
    let serviceStatus: SyncServiceStatus?
    // Why TablePro Sync is unavailable, in the person's terms; the code goes to the log.
    let serviceProblem: String?
    let showsLastSynced: Bool
    // On TablePro Sync, the last pass that got through as the core keeps it, so a launch while offline still shows it.
    let lastSynced: Date?
    let offersSyncNow: Bool
    let showsCategories: Bool
    // Query history has no switch: on TablePro Sync it goes while the server takes it, and What Syncs says which runs
    // stay on this Mac (core ADR 0107).
    let showsHistory: Bool
    let offersICloudDataDeletion: Bool
    let serverPolicies: [SyncServerPolicy]
    let waitingApprovals: Int
    let waitingConflicts: Int
    // The status row says what waits in place of Up to Date, and offers Review or Resolve wherever it shows.
    let waitsInStatus: Bool
    // With no status row, as with sync off and Team Library values waiting, what waits gets a row of its own.
    let showsWaitingRow: Bool

    init(_ inputs: SyncPaneInputs) {
        let policies = Self.serverPolicies(inputs.scopes)
        // The server's switch takes TablePro Sync away as a new choice, and never moves a Mac already on it.
        let allowed = inputs.choices.providers.map { SyncProviderSetting($0) }
            .filter { $0 != .tableproSync || !policies.contains(.personalSyncOff) }
        options = SyncProviderSetting.allCases.filter { allowed.contains($0) || $0 == inputs.provider }
        isPickerLocked = inputs.choices.locked
        managedNote = Self.managedNote(inputs.choices)
        let newIdentity = inputs.engine?.phase == .newIdentity
        asksNewIdentity = newIdentity
        let unfinishedMoveBack = inputs.unfinishedMoveBack && inputs.provider == .tableproSync
        showsUnfinishedMoveBack = unfinishedMoveBack

        let iCloudAllowed = allowed.contains(.iCloud)
        let serviceAllowed = allowed.contains(.tableproSync)
        let iCloudLicensed = inputs.iCloudAccess == .available
        // Past grace the service still serves pulls, so the provider stays and says so.
        let serviceLicensed = inputs.serviceAccess == .available || inputs.serviceAccess == .expired

        switch inputs.provider {
        case .iCloud:
            // The coordinator reads both engine phases as an unexpected error; they have states of their own here.
            let presentation = SyncStatusPresentation(status: inputs.iCloudStatus)
            let pullOnly = inputs.engine?.phase == .pullOnly
            let live = iCloudLicensed && iCloudAllowed && !newIdentity && !pullOnly
            // A forced TablePro Sync keeps the Mac on a stopped iCloud until the person reviews the move from it.
            let forcedService = inputs.choices.forced == .tableproSync
            if forcedService {
                licenseGate = inputs.serviceAccess == .available ? nil : .serviceSync
            } else {
                licenseGate = iCloudLicensed || !iCloudAllowed ? nil : .iCloudSync
            }
            iCloudNotice = live ? presentation.notice : nil
            if pullOnly {
                serviceNotice = .pullOnly(selfHosted: inputs.serverLicense != nil)
            } else if forcedService, inputs.serviceAccess == .available, !policies.contains(.personalSyncOff) {
                serviceNotice = .awaitsMove
            } else {
                serviceNotice = nil
            }
            showsICloudStatus = live && presentation.notice == nil
            serviceStatus = nil
            serviceProblem = nil
            showsLastSynced = live
            lastSynced = inputs.iCloudLastSynced
            offersSyncNow = live && presentation.offersSyncNow
        case .tableproSync:
            // The stored provider changes only once a move returned, so a Mac on TablePro Sync has moved.
            let refused = policies.contains(.personalSyncOff)
            licenseGate = inputs.serviceAccess == .available ? nil : .serviceSync
            iCloudNotice = nil
            if unfinishedMoveBack {
                serviceNotice = nil
            } else if inputs.choices.forced == .icloud {
                serviceNotice = .awaitsMoveBack
            } else {
                serviceNotice = refused || !serviceLicensed ? nil : Self.serviceNotice(inputs)
            }
            showsICloudStatus = false
            let live = serviceLicensed && !newIdentity && !refused
            let status = live ? Self.serviceStatus(inputs.engine?.phase, problem: inputs.engine?.problem) : nil
            serviceStatus = status
            serviceProblem = status == .unavailable ? inputs.engine?.problem.map(ProviderMoves.message(forCode:)) : nil
            // The engine keeps the last sync, so the row waits for it rather than say Never.
            showsLastSynced = live && status != .connecting
            lastSynced = inputs.engine?.lastSyncedMs.map { Date(timeIntervalSince1970: Double($0) / 1_000) }
            offersSyncNow = live && status != .syncing && status != .connecting
        case .off:
            let forcedService = inputs.choices.forced == .tableproSync
            // A forced TablePro Sync on a Mac that is not signed in leaves sync off, and the gate says why.
            licenseGate = forcedService && inputs.serviceAccess != .available ? .serviceSync : nil
            iCloudNotice = nil
            serviceNotice = forcedService && inputs.serviceAccess == .available && !policies.contains(.personalSyncOff)
                ? .awaitsUpload
                : nil
            showsICloudStatus = false
            serviceStatus = nil
            serviceProblem = nil
            showsLastSynced = false
            lastSynced = nil
            offersSyncNow = false
        }

        // The categories apply before the first upload, so they show while sync is off too.
        showsCategories = (iCloudAllowed && iCloudLicensed) || (serviceAllowed && serviceLicensed)
        offersICloudDataDeletion = inputs.offersICloudDataDeletion
        serverPolicies = inputs.provider == .tableproSync ? policies : []
        showsHistory = inputs.provider == .tableproSync && showsCategories
            && !policies.contains(.historyOff) && !policies.contains(.personalSyncOff)

        waitingApprovals = max(inputs.waitingApprovals, 0)
        waitingConflicts = max(inputs.waitingConflicts, 0)
        let waits = waitingApprovals > 0 || waitingConflicts > 0
        let idle = (showsICloudStatus && inputs.iCloudStatus == .idle) || serviceStatus == .upToDate
        waitsInStatus = waits && idle
        showsWaitingRow = waits && !showsICloudStatus && serviceStatus == nil
    }

    // Review shows beside the status while anything waits, whatever the status says.
    var offersReview: Bool {
        waitingApprovals > 0
    }

    var offersResolve: Bool {
        waitingConflicts > 0
    }

    // Approvals first, so the status of a Mac with no conflict reads as it did before conflicts were named.
    var waitingTitle: String? {
        waitingLines.first
    }

    // While a pass runs or the status names a problem, what waits stays in sight under it.
    var waitingDetail: String? {
        let lines = waitsInStatus || showsWaitingRow ? Array(waitingLines.dropFirst()) : waitingLines
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }

    private var waitingLines: [String] {
        var lines: [String] = []
        if waitingApprovals > 0 {
            lines.append(SyncApprovalPresentation.waitingLine(waitingApprovals))
        }
        if waitingConflicts > 0 {
            lines.append(TeamLibrarySyncDescription.waitingConflicts(waitingConflicts))
        }
        return lines
    }

    // Passwords on this server stay on this Mac, so the switch has nothing to turn on.
    var passwordsOffOnServer: Bool {
        serverPolicies.contains(.passwordsOff) || serverPolicies.contains(.personalSyncOff)
    }

    // Shows what is in effect, as a setting a profile manages does; the stored choice comes back once the server allows it.
    func passwordSwitch(_ settings: SyncSettings) -> Bool {
        !passwordsOffOnServer && settings.passwordSwitch(on: settings.provider)
    }

    // `personal_sync` off holds history too, so it is the one notice then.
    static func serverPolicies(_ scopes: [ScopeStatusInfo]) -> [SyncServerPolicy] {
        let personal = scopes.first { $0.scope == "personal" }
        let history = scopes.first { $0.scope == "history" }
        if personal?.personalSync == false || history?.personalSync == false {
            return [.personalSyncOff]
        }
        var policies: [SyncServerPolicy] = []
        if personal?.passwordSync == false {
            policies.append(.passwordsOff)
        }
        if history?.historySync == false {
            policies.append(.historyOff)
        }
        return policies
    }

    private static func managedNote(_ choices: PersonalSyncChoices) -> SyncManagedNote? {
        guard choices.locked else { return nil }
        guard let forced = choices.forced else { return .noProvider }
        return .forced(SyncProviderSetting(forced))
    }

    private static func serviceNotice(_ inputs: SyncPaneInputs) -> SyncServiceNotice? {
        let selfHosted = inputs.serverLicense != nil
        let writable = inputs.scopes.first { $0.scope == "personal" }?.writable ?? true
        if inputs.engine?.phase == .pullOnly || inputs.serviceAccess == .expired || !writable {
            return .pullOnly(selfHosted: selfHosted)
        }
        if let license = inputs.serverLicense, license.state == .grace {
            return .grace(until: license.graceEndsAt)
        }
        return nil
    }

    private static func serviceStatus(_ phase: SyncPhaseTag?, problem: String?) -> SyncServiceStatus {
        // A keychain that has not answered yet is a wait the core retries on its own, never a failure.
        if let problem, SyncEngineRules.error(forProblem: problem) == .waitingForKeychain {
            return .waiting
        }
        return switch phase {
        // A pass that failed leaves its code, never up to date; after a clean one the count of changes waiting takes the
        // place of Up to Date in the row.
        case .idle, .needsApproval: problem.map(afterFailedPass) ?? .upToDate
        case .syncing: .syncing
        case .waiting: .waiting
        case .pullOnly: .downloadOnly
        case .off: .off
        // On TablePro Sync before the engine opens: it is neither off nor known yet (E2E F21).
        case .none: .connecting
        case .unavailable, .zoneRemoved, .newIdentity: .unavailable
        }
    }

    // The core's scheduler tries the failures it can get past by itself again; any other waits for the person.
    private static func afterFailedPass(_ code: String) -> SyncServiceStatus {
        switch code {
        // The pass gave way, or held a record this build cannot read and synced the rest.
        case "sync.cancelled", "sync.adapter.unreadable":
            .upToDate
        case "sync.network", "sync.server", "sync.rate_limited", "sync.restore_check_unavailable", "sync.state.busy",
             "account.unreachable":
            .waiting
        default:
            .unavailable
        }
    }
}
