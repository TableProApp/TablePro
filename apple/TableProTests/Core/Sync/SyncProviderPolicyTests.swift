import Foundation
@testable import TablePro
import TableProFFI
import TableProSyncTransport
import Testing

@MainActor
struct SyncProviderPolicyTests {
    @Test("No key leaves the person's provider as it is", arguments: SyncProviderSetting.allCases)
    func absentKeyKeepsTheProvider(provider: SyncProviderSetting) {
        let open = ManagedPolicySnapshot()

        #expect(SyncProviderPolicy.settledProvider(provider, under: open, movesFromICloud: true) == provider)
        #expect(SyncProviderPolicy.iCloud(open) == .init(isAllowed: true, isLocked: false))
        #expect(SyncProviderPolicy.disableReason(open) == nil)
        #expect(SyncProviderPolicy.choices(open).providers == [.off, .icloud, .tableproSync])
    }

    @Test("A profile that names only iCloud turns iCloud on as the person would, and locks it")
    func forcedICloudTurnsSyncOn() {
        let forced = ManagedPolicySnapshot(personalSyncProvider: ["icloud"])

        #expect(SyncProviderPolicy.settledProvider(.off, under: forced, movesFromICloud: true) == .iCloud)
        #expect(SyncProviderPolicy.settledProvider(.iCloud, under: forced, movesFromICloud: true) == .iCloud)
        // Data on TablePro Sync goes back only through the move back the person confirms.
        #expect(SyncProviderPolicy.settledProvider(.tableproSync, under: forced, movesFromICloud: true) == .tableproSync)
        #expect(SyncProviderPolicy.iCloud(forced) == .init(isAllowed: true, isLocked: true))
    }

    @Test("A profile that names only TablePro Sync stops iCloud and keeps a Mac where its data is until it moves")
    func forcedTableProSync() {
        let forced = ManagedPolicySnapshot(personalSyncProvider: ["tablepro-sync"])

        // On a stopped iCloud, so the move the person confirms is the one from iCloud, not a first upload. A Mac that
        // never synced with iCloud has no iCloud data to move, and goes off for the first upload.
        #expect(SyncProviderPolicy.settledProvider(.iCloud, under: forced, movesFromICloud: true) == .iCloud)
        #expect(SyncProviderPolicy.settledProvider(.iCloud, under: forced, movesFromICloud: false) == .off)
        #expect(SyncProviderPolicy.settledProvider(.off, under: forced, movesFromICloud: true) == .off)
        #expect(SyncProviderPolicy.settledProvider(.tableproSync, under: forced, movesFromICloud: true) == .tableproSync)
        #expect(SyncProviderPolicy.iCloud(forced) == .init(isAllowed: false, isLocked: true))
        #expect(SyncProviderPolicy.disableReason(forced) == .managedPolicy)
    }

    @Test("iCloud taken away turns it off and leaves TablePro Sync where the profile allows it")
    func iCloudTakenAway() {
        let profiles = [
            ManagedPolicySnapshot(personalSyncProvider: ["off"]),
            ManagedPolicySnapshot(personalSyncProvider: []),
            ManagedPolicySnapshot(iCloudSyncAllowed: false),
            ManagedPolicySnapshot(personalSyncProvider: ["icloud"], iCloudSyncAllowed: false),
            ManagedPolicySnapshot(personalSyncProvider: ["off", "tablepro-sync"])
        ]
        for profile in profiles {
            #expect(SyncProviderPolicy.settledProvider(.iCloud, under: profile, movesFromICloud: true) == .off, "\(profile)")
            #expect(!SyncProviderPolicy.iCloud(profile).isAllowed, "\(profile)")
            #expect(SyncProviderPolicy.disableReason(profile) == .managedPolicy, "\(profile)")
        }
        let iCloudOff = ManagedPolicySnapshot(iCloudSyncAllowed: false)
        #expect(SyncProviderPolicy.settledProvider(.tableproSync, under: iCloudOff, movesFromICloud: true) == .tableproSync)
        #expect(SyncProviderPolicy.iCloud(iCloudOff) == .init(isAllowed: false, isLocked: false))
    }

    @Test("TablePro Sync taken away turns it off, and never moves the Mac to iCloud")
    func tableProSyncTakenAway() {
        let both = ManagedPolicySnapshot(personalSyncProvider: ["off", "icloud"])

        #expect(SyncProviderPolicy.settledProvider(.tableproSync, under: both, movesFromICloud: true) == .off)
        #expect(SyncProviderPolicy.settledProvider(.iCloud, under: both, movesFromICloud: true) == .iCloud)
        #expect(SyncProviderPolicy.iCloud(both) == .init(isAllowed: true, isLocked: false))
    }

    @Test("A profile whose list is empty leaves no provider, whatever was chosen")
    func emptyListLeavesNone() {
        let none = ManagedPolicySnapshot(personalSyncProvider: [])

        #expect(SyncProviderPolicy.choices(none).providers.isEmpty)
        #expect(SyncProviderPolicy.choices(none).locked)
        #expect(SyncProviderPolicy.settledProvider(.tableproSync, under: none, movesFromICloud: true) == .off)
    }
}
