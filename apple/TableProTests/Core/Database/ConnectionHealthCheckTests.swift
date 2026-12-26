import Foundation
@testable import TablePro
import Testing

struct ConnectionHealthCheckTests {
    private static let neonHost = "ep-cool-darkness-123456.us-east-2.aws.neon.tech"

    @Test("on demand schedules nothing")
    func onDemandHasNoInterval() {
        #expect(ConnectionHealthCheck.onDemand.interval(forHost: "db.example.com") == nil)
    }

    @Test("automatic checks every 30 seconds, except a server that suspends when idle")
    func automaticLeavesASuspendingServerAlone() {
        #expect(ConnectionHealthCheck.automatic.interval(forHost: "db.example.com") == .seconds(30))
        #expect(ConnectionHealthCheck.automatic.interval(forHost: Self.neonHost) == nil)
        #expect(ConnectionHealthCheck.automatic.interval(forHost: "abc.us-east-1.aws.clickhouse.cloud") == nil)
    }

    @Test("an interval the user chose applies to every server", arguments: ["db.example.com", neonHost])
    func pollingSettingsCarryTheirInterval(host: String) {
        #expect(ConnectionHealthCheck.every30Seconds.interval(forHost: host) == .seconds(30))
        #expect(ConnectionHealthCheck.every5Minutes.interval(forHost: host) == .seconds(300))
        #expect(ConnectionHealthCheck.every15Minutes.interval(forHost: host) == .seconds(900))
    }

    @Test("an answer from a server that can suspend after a minute is trusted for a minute")
    func freshnessFollowsTheServer() {
        #expect(ConnectionHealthCheck.freshness(forHost: "db.example.com") == .seconds(300))
        #expect(ConnectionHealthCheck.freshness(forHost: Self.neonHost) == .seconds(60))
    }

    @Test("an answer stays worth believing until the freshness window closes")
    func freshnessIsMeasuredFromTheLastAnswer() {
        let answered = Date()

        let window = ConnectionHealthCheck.freshness
        #expect(ConnectionHealthCheck.isFresh(answered, within: window, now: answered))
        #expect(ConnectionHealthCheck.isFresh(answered, within: window, now: answered.addingTimeInterval(299)))
        #expect(!ConnectionHealthCheck.isFresh(answered, within: window, now: answered.addingTimeInterval(300)))
        #expect(!ConnectionHealthCheck.isFresh(answered, within: window, now: answered.addingTimeInterval(3_600)))
    }

    @Test("settings saved before the option existed decode to the default")
    func absentKeyDecodesToTheDefault() throws {
        let json = Data(#"{"startupBehavior":"reopenLast"}"#.utf8)

        let decoded = try JSONDecoder().decode(GeneralSettings.self, from: json)

        #expect(decoded.connectionHealthCheck == .automatic)
    }

    // Saved with the rest of General whether or not anyone chose it.
    @Test("the old default of 30 seconds reads as automatic")
    func storedOldDefaultIsAutomatic() throws {
        let json = Data(#"{"connectionHealthCheck":30}"#.utf8)

        let decoded = try JSONDecoder().decode(GeneralSettings.self, from: json)

        #expect(decoded.connectionHealthCheck == .automatic)
    }

    // A newer Mac can sync an interval this build has no case for; throwing would reset all of General.
    @Test("an interval from a newer version falls back instead of failing the whole decode")
    func unknownIntervalFallsBack() throws {
        let json = Data(#"{"startupBehavior":"reopenLast","connectionHealthCheck":600,"queryTimeoutSeconds":90}"#.utf8)

        let decoded = try JSONDecoder().decode(GeneralSettings.self, from: json)

        #expect(decoded.connectionHealthCheck == .automatic)
        #expect(decoded.queryTimeoutSeconds == 90, "The rest of General survives an interval it does not know")
    }

    @Test("the choice survives a round trip through storage")
    func choiceRoundTrips() throws {
        var settings = GeneralSettings.default
        settings.connectionHealthCheck = .onDemand

        let data = try JSONEncoder().encode(settings)
        let decoded = try JSONDecoder().decode(GeneralSettings.self, from: data)

        #expect(decoded.connectionHealthCheck == .onDemand)
    }

    @Test("every option is offered to the picker exactly once")
    func everyOptionIsSelectable() {
        let cases = ConnectionHealthCheck.allCases

        #expect(cases.count == 5)
        #expect(Set(cases.map(\.id)).count == cases.count)
        #expect(cases.allSatisfy { !$0.title.isEmpty })
    }

    @Test("stored values keep their raw values, so synced settings still decode")
    func rawValuesAreStable() {
        #expect(ConnectionHealthCheck.allCases.map(\.rawValue) == [30, -30, 300, 900, 0])
    }
}
