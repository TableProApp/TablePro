import Combine
import Foundation
@testable import TablePro
import TableProMCP
import TableProMCPTestSupport
import TableProTestSupport
import Testing

@MainActor
struct MCPSubscriptionEventSourceTests {
    enum Change: CaseIterable {
        case connectionSaved, libraryPulled, aiSettingsSaved, projectSwitched
    }

    @Test("A client hears that its list changed when a connection is blocked or hidden from AI", arguments: Change.allCases)
    func listChangeReachesTheClient(change: Change) async throws {
        let visible = MutableConnectionSet(SubscriptionFixtures.bothConnections)
        let registry = SubscriptionFixtures.registry({ await visible.value })
        let events = AppEvents()
        let projectScopeChanged = PassthroughSubject<Void, Never>()
        let source = MCPSubscriptionEventSource(
            registry: registry,
            appEvents: events,
            projectScopeChanged: projectScopeChanged.eraseToAnyPublisher()
        )
        let sink = RecordingResponderSink()
        await registry.open(
            SubscriptionFixtures.stream(.number(1)),
            filter: MCPSubscriptionFilter(resourcesListChanged: true),
            responder: MCPResponder(sink: sink, requestId: .number(1)),
            principal: SubscriptionFixtures.principal()
        )
        source.start()
        defer { source.stop() }

        await visible.set([SubscriptionFixtures.granted])
        switch change {
        case .connectionSaved: events.connectionUpdated.send(SubscriptionFixtures.denied)
        case .libraryPulled: events.connectionUpdated.send(nil)
        case .aiSettingsSaved: events.aiSettingsChanged.send(())
        case .projectSwitched: projectScopeChanged.send(())
        }

        try await waitUntil { await sink.sseFrames.count == 1 }
        await registry.closeAll()
    }
}
