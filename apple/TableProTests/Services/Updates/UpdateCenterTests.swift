import Combine
import Foundation
@testable import TablePro
import Testing

@MainActor
final class UpdateCenterFixture {
    let phase = CurrentValueSubject<AppUpdatePhase, Never>(.idle)
    let plugins = CurrentValueSubject<[StagedPluginUpdate], Never>([])
    let canCheck = CurrentValueSubject<Bool, Never>(false)
    private(set) var checks = 0
    private(set) var relaunches = 0
    private(set) var center: UpdateCenter!

    init() {
        center = UpdateCenter(
            appPhase: phase.eraseToAnyPublisher(),
            stagedPlugins: plugins.eraseToAnyPublisher(),
            canCheckForUpdates: canCheck.eraseToAnyPublisher(),
            checkForUpdates: { [unowned self] in checks += 1 },
            relaunch: { [unowned self] in relaunches += 1 }
        )
    }

    static let release = UpdateRelease(version: "0.85.0", releaseNotesURL: nil)
}

@MainActor
struct UpdateCenterTests {
    @Test("The status follows the updater's phase and the staged plugins")
    func statusFollowsItsSources() {
        let fixture = UpdateCenterFixture()

        fixture.phase.send(.available(UpdateCenterFixture.release))
        #expect(fixture.center.status.indicator == .updateAvailable)

        fixture.phase.send(.idle)
        fixture.plugins.send([StagedPluginUpdate(name: "PostgreSQL", version: "1.4.2")])
        #expect(fixture.center.status.indicator == .relaunchToUpdate)
    }

    @Test("Checking and a deferred update open Sparkle's window; a ready update relaunches")
    func primaryActionRoutes() {
        let fixture = UpdateCenterFixture()

        fixture.center.performPrimaryAction()
        fixture.phase.send(.available(UpdateCenterFixture.release))
        fixture.center.performPrimaryAction()
        #expect(fixture.checks == 2)
        #expect(fixture.relaunches == 0)

        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))
        fixture.center.performPrimaryAction()
        #expect(fixture.checks == 2)
        #expect(fixture.relaunches == 1)
    }

    @Test("A notice that needs a newer app checks for one even when only plugins are staged")
    func appUpdateActionIgnoresStagedPlugins() {
        let fixture = UpdateCenterFixture()
        fixture.plugins.send([StagedPluginUpdate(name: "PostgreSQL", version: nil)])
        fixture.canCheck.send(true)

        fixture.center.performAppUpdateAction()
        #expect(fixture.checks == 1)
        #expect(fixture.relaunches == 0)

        fixture.canCheck.send(false)
        #expect(!fixture.center.isAppUpdateActionEnabled)

        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))
        #expect(fixture.center.isAppUpdateActionEnabled)
        fixture.center.performAppUpdateAction()
        #expect(fixture.relaunches == 1)
    }

    @Test("A pending update stays actionable when Sparkle cannot start a new check")
    func pendingUpdateIsActionableWithoutChecks() {
        let fixture = UpdateCenterFixture()
        #expect(!fixture.center.isPrimaryActionEnabled)

        fixture.canCheck.send(true)
        #expect(fixture.center.isPrimaryActionEnabled)

        fixture.canCheck.send(false)
        fixture.phase.send(.readyToInstall(UpdateCenterFixture.release))
        #expect(fixture.center.isPrimaryActionEnabled)
    }
}
