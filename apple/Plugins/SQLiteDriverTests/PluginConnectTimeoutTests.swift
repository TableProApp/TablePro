import Foundation
import Testing

struct PluginConnectTimeoutTests {
    @Test("Millisecond timeout takes precedence over seconds")
    func millisecondsTakePrecedence() {
        let fields = [
            "connectTimeoutMilliseconds": "1250",
            "connectTimeoutSeconds": "9"
        ]

        #expect(PluginConnectTimeout.milliseconds(in: fields, default: 60_000) == 1_250)
    }

    @Test("Seconds are converted when milliseconds are absent")
    func secondsFallback() {
        let fields = ["connectTimeoutSeconds": "2.5"]

        #expect(PluginConnectTimeout.milliseconds(in: fields, default: 60_000) == 2_500)
        #expect(PluginConnectTimeout.seconds(in: fields, default: 60) == 2.5)
    }

    @Test("Invalid milliseconds fall back to valid seconds")
    func invalidMillisecondsFallBackToSeconds() {
        let invalidMilliseconds = [
            "connectTimeoutMilliseconds": "invalid",
            "connectTimeoutSeconds": "2"
        ]

        #expect(PluginConnectTimeout.milliseconds(in: invalidMilliseconds, default: 60_000) == 2_000)
    }

    @Test("Missing or invalid timeout values keep the driver default")
    func invalidValuesKeepDefault() {
        let invalidSeconds = ["connectTimeoutSeconds": "NaN"]

        #expect(PluginConnectTimeout.milliseconds(in: invalidSeconds, default: 120_000) == 120_000)
        #expect(PluginConnectTimeout.milliseconds(in: [:], default: 30_000) == 30_000)
    }

    @Test("Finite configured values are clamped to the supported bounds")
    func clampsConfiguredValues() {
        #expect(
            PluginConnectTimeout.milliseconds(
                in: ["connectTimeoutMilliseconds": "0"],
                default: 60_000
            ) == 1
        )
        #expect(
            PluginConnectTimeout.milliseconds(
                in: ["connectTimeoutSeconds": "-30"],
                default: 60_000
            ) == 1
        )
        #expect(
            PluginConnectTimeout.milliseconds(
                in: ["connectTimeoutSeconds": "999999"],
                default: 60_000
            ) == PluginConnectTimeout.maximumMilliseconds
        )
    }

    @Test("Fractional milliseconds truncate after seconds conversion")
    func truncatesFractionalMilliseconds() {
        #expect(
            PluginConnectTimeout.milliseconds(
                in: ["connectTimeoutSeconds": "1.2349"],
                default: 60_000
            ) == 1_234
        )
    }

    @Test("Every pair of fields the app writes reads back as its milliseconds", arguments: [
        ("1", "1", 1), ("3", "2500", 2_500), ("30", "30000", 30_000), ("600", "599999", 599_999), ("600", "600000", 600_000)
    ])
    func hostWrittenFields(seconds: String, milliseconds: String, expected: Int) {
        let fields = ["connectTimeoutSeconds": seconds, "connectTimeoutMilliseconds": milliseconds]

        #expect(PluginConnectTimeout.milliseconds(in: fields, default: 10_000) == expected)
        #expect(PluginConnectTimeout.seconds(in: fields, default: 10) == TimeInterval(expected) / 1_000)
    }

    @Test("The configured timeout ignores what the first connect has left")
    func configuredTimeoutIgnoresRemainder() {
        let fields = ["connectTimeoutSeconds": "30", "connectTimeoutMilliseconds": "1200"]

        #expect(PluginConnectTimeout.configuredMilliseconds(in: fields, default: 10_000) == 30_000)
        #expect(PluginConnectTimeout.configuredMilliseconds(in: [:], default: 10_000) == 10_000)
        #expect(PluginConnectTimeout.configuredMilliseconds(in: ["other": "7"], key: "other", default: 10_000) == 7_000)
    }

    @Test("Values past the range of Int are clamped", arguments: [
        ("-1e300", 1), (String(Int64.min), 1), ("1e300", 3_600_000), ("1e308", 3_600_000), (String(Int64.max), 3_600_000)
    ])
    func clampsValuesPastIntRange(raw: String, expected: Int) {
        #expect(PluginConnectTimeout.milliseconds(in: ["connectTimeoutMilliseconds": raw], default: 10_000) == expected)
        #expect(PluginConnectTimeout.milliseconds(in: ["connectTimeoutSeconds": raw], default: 10_000) == expected)
    }

    @Test("A native timeout is clamped to the supported bounds")
    func clampsMilliseconds() {
        #expect(PluginConnectTimeout.clamped(Int.min) == 1)
        #expect(PluginConnectTimeout.clamped(4_200) == 4_200)
        #expect(PluginConnectTimeout.clamped(Int.max) == PluginConnectTimeout.maximumMilliseconds)
    }

    @Test("Connect deadline reports the remaining monotonic budget")
    func remainingDeadlineBudget() {
        let start = ContinuousClock.now
        let deadline = PluginConnectDeadline(milliseconds: 2_500, now: start)

        #expect(deadline.remainingMilliseconds(at: start) == 2_500)
        #expect(deadline.remainingMilliseconds(at: start.advanced(by: .milliseconds(1_200))) == 1_300)
        #expect(deadline.remainingMilliseconds(at: start.advanced(by: .seconds(3))) == 1)
    }

    @Test("AWS credential phases keep the original monotonic deadline")
    func awsSessionBudgetKeepsOriginalDeadline() {
        let start = ContinuousClock.now
        let deadline = PluginConnectDeadline(milliseconds: 2_500, now: start)
        let budget = PluginAWSConnectSessionBudget(
            deadline: deadline,
            now: start.advanced(by: .milliseconds(500)),
            systemUptime: 100
        )

        #expect(budget.remainingSeconds == 2)
        #expect(budget.expiresAtUptime == 102)

        let laterPhase = PluginAWSConnectSessionBudget(expiresAtUptime: budget.expiresAtUptime, now: 101.25)
        #expect(laterPhase?.remainingSeconds == 0.75)
        #expect(PluginAWSConnectSessionBudget(expiresAtUptime: budget.expiresAtUptime, now: 102) == nil)
    }

    @Test("Connect phase restores the driver's normal request timeout")
    func connectPhaseRestoresFallback() {
        let phase = PluginConnectTimeoutPhase(
            deadline: PluginConnectDeadline(milliseconds: 2_500)
        )

        #expect(phase.remainingSeconds(or: 90) <= 2.5)
        #expect(phase.remainingSeconds(or: 90) > 2)

        phase.finish()
        #expect(phase.remainingSeconds(or: 90) == 90)
    }
}
