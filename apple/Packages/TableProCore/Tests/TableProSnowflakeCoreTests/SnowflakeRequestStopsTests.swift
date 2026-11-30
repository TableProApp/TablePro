import TableProSnowflakeCore
import Testing

struct SnowflakeRequestStopsTests {
    @Test("A Stop aborts its owner's user statements and app reads, never the host's cleanup")
    func stopSparesCleanup() {
        let stops = SnowflakeRequestStops()
        stops.register("user", owner: "tab", kind: .user)
        stops.register("search", owner: "tab", kind: .app)
        stops.register("rollback", owner: "tab", kind: .cleanup)

        let aborted = stops.stop(owner: "tab")

        #expect(aborted == ["user", "search"])
        #expect(stops.refusesSend(of: "user"))
        #expect(stops.refusesSend(of: "search"))
        #expect(!stops.refusesSend(of: "rollback"))
    }

    @Test("A Stop reaches only its own owner's requests")
    func stopStaysWithItsOwner() {
        let stops = SnowflakeRequestStops()
        stops.register("mine", owner: "tab", kind: .user)
        stops.register("sidebar", owner: "metadata", kind: .app)

        let aborted = stops.stop(owner: "tab")

        #expect(aborted == ["mine"])
        #expect(!stops.refusesSend(of: "sidebar"))
    }

    @Test("A request that starts after a Stop is not covered by it")
    func laterRequestIsNotCovered() {
        let stops = SnowflakeRequestStops()
        _ = stops.stop(owner: "tab")
        stops.register("next", owner: "tab", kind: .user)

        #expect(!stops.refusesSend(of: "next"))
    }

    @Test("A finished request leaves nothing for a later Stop or send check")
    func finishedRequestLeavesNothing() {
        let stops = SnowflakeRequestStops()
        stops.register("done", owner: "tab", kind: .user)
        _ = stops.stop(owner: "tab")
        stops.finish("done")

        #expect(stops.stop(owner: "tab").isEmpty)
        #expect(!stops.refusesSend(of: "done"))
    }

    @Test("An unmarked statement such as Database Search is the app's, and the host's cleanup mark wins over the user's")
    func kindFollowsTheHostsMarks() {
        #expect(SnowflakeRequestStops.Kind(isUserStatement: false, isHostCleanup: false) == .app)
        #expect(SnowflakeRequestStops.Kind(isUserStatement: true, isHostCleanup: false) == .user)
        #expect(SnowflakeRequestStops.Kind(isUserStatement: false, isHostCleanup: true) == .cleanup)
        #expect(SnowflakeRequestStops.Kind(isUserStatement: true, isHostCleanup: true) == .cleanup)
    }
}
