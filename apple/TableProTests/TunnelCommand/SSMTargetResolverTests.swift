//
//  SSMTargetResolverTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro
import TableProProcess
import TableProTestSupport

struct SSMTargetResolverTests {
    private static let lookup = SSMTargetLookup(
        command: ProcessCommand(
            executable: URL(fileURLWithPath: "/usr/local/bin/aws"),
            arguments: ["ssm", "describe-instance-information"],
            environment: [:]
        ),
        tagKey: "Name",
        tagValue: "db-bastion",
        region: "eu-west-1"
    )

    private static func node(
        _ id: String,
        _ status: String = "Online",
        _ type: String = "EC2Instance",
        pinged seconds: TimeInterval? = 1_700_000_000
    ) -> SSMManagedNode {
        SSMManagedNode(
            instanceId: id,
            pingStatus: status,
            resourceType: type,
            lastPing: seconds.map(Date.init(timeIntervalSince1970:))
        )
    }

    private static func answering(_ json: String, exitCode: Int32 = 0, stderr: String = "") -> SSMTargetResolver {
        SSMTargetResolver { _ in
            SSMLookupOutput(exitCode: exitCode, standardOutput: Data(json.utf8), standardError: stderr)
        }
    }

    private static func resolve(with resolver: SSMTargetResolver) async throws -> String {
        try await resolver.resolve(
            lookup,
            deadline: ConnectionDeadline(configuredSeconds: 30),
            timeoutEndpoint: .tunnel("db.internal:5432")
        )
    }

    @Test("the CLI's answer is read whether it prints ISO 8601 with six fraction digits or epoch seconds")
    func parsesBothTimestampForms() throws {
        let json = """
            {"InstanceInformationList": [
              {"InstanceId": "i-0aaaaaaaaaaaaaaa1", "PingStatus": "Online", "ResourceType": "EC2Instance",
               "LastPingDateTime": "2026-12-09T10:20:30.250000+00:00"},
              {"InstanceId": "i-0bbbbbbbbbbbbbbb2", "PingStatus": "ConnectionLost", "ResourceType": "EC2Instance",
               "LastPingDateTime": 1700000000.5},
              {"InstanceId": "mi-0ccccccccccccccc3", "PingStatus": "Online", "ResourceType": "ManagedInstance"}
            ]}
            """
        let nodes = try SSMTargetResolver.parseNodes(Data(json.utf8))

        let iso = try #require(ISO8601DateFormatter().date(from: "2026-12-09T10:20:30+00:00"))
        #expect(nodes.map { $0.instanceId } == ["i-0aaaaaaaaaaaaaaa1", "i-0bbbbbbbbbbbbbbb2", "mi-0ccccccccccccccc3"])
        #expect(nodes[0].lastPing == iso.addingTimeInterval(0.25))
        #expect(nodes[1].lastPing == Date(timeIntervalSince1970: 1_700_000_000.5))
        #expect(nodes[1].pingStatus == "ConnectionLost")
        #expect(nodes[2].lastPing == nil)
        #expect(nodes[2].resourceType == "ManagedInstance")
    }

    @Test("an answer with no list reads as no nodes")
    func missingListIsEmpty() throws {
        #expect(try SSMTargetResolver.parseNodes(Data("{}".utf8)).isEmpty)
    }

    @Test("the freshest online EC2 instance is picked, and a tie goes to the lower id")
    func picksFreshestOnlineInstance() {
        let nodes = [
            Self.node("i-0000000000000000a", pinged: 100),
            Self.node("i-0000000000000000c", pinged: 300),
            Self.node("i-0000000000000000b", pinged: 300),
            Self.node("i-0000000000000000d", "ConnectionLost", pinged: 900),
            Self.node("mi-0000000000000000e", "Online", "ManagedInstance", pinged: 900),
        ]
        #expect(SSMTargetResolver.pick(from: nodes)?.instanceId == "i-0000000000000000b")
        #expect(SSMTargetResolver.pick(from: Array(nodes.reversed()))?.instanceId == "i-0000000000000000b")
    }

    @Test("an online instance with no ping time is picked only when nothing fresher is online")
    func unknownPingTimeLosesToAKnownOne() {
        let nodes = [Self.node("i-0000000000000000a", pinged: nil), Self.node("i-0000000000000000b", pinged: 5)]
        #expect(SSMTargetResolver.pick(from: nodes)?.instanceId == "i-0000000000000000b")
    }

    @Test("resolve returns the picked instance and runs the lookup's own command")
    func resolveReturnsThePick() async throws {
        let ran = LockedBox<ProcessCommand?>(nil)
        let resolver = SSMTargetResolver { command in
            ran.set(command)
            return SSMLookupOutput(
                exitCode: 0,
                standardOutput: Data(#"""
                    {"InstanceInformationList": [
                      {"InstanceId": "i-0123456789abcdef0", "PingStatus": "Online", "ResourceType": "EC2Instance",
                       "LastPingDateTime": "2026-12-09T10:20:30.123456+00:00"}
                    ]}
                    """#.utf8),
                standardError: ""
            )
        }

        #expect(try await Self.resolve(with: resolver) == "i-0123456789abcdef0")
        #expect(ran.value == Self.lookup.command)
    }

    @Test("no node carrying the tag fails with the tag and the region")
    func nothingFound() async {
        await #expect(throws: TunnelCommandError.ssmTargetNotFound(tagKey: "Name", tagValue: "db-bastion", region: "eu-west-1")) {
            _ = try await Self.resolve(with: Self.answering(#"{"InstanceInformationList": []}"#))
        }
    }

    @Test("nodes that carry the tag but are not online are named with their status")
    func noneOnline() async {
        let json = #"""
            {"InstanceInformationList": [
              {"InstanceId": "i-0123456789abcdef0", "PingStatus": "ConnectionLost", "ResourceType": "EC2Instance"}
            ]}
            """#
        let expected = TunnelCommandError.ssmTargetOffline(
            tagKey: "Name",
            tagValue: "db-bastion",
            nodes: [Self.node("i-0123456789abcdef0", "ConnectionLost", pinged: nil)]
        )
        await #expect(throws: expected) {
            _ = try await Self.resolve(with: Self.answering(json))
        }
        #expect(expected.errorDescription?.contains("i-0123456789abcdef0 (ConnectionLost)") == true)
    }

    @Test("an identity without ssm:DescribeInstanceInformation gets the permission named")
    func accessDenied() async {
        let stderr = """
            An error occurred (AccessDeniedException) when calling the DescribeInstanceInformation operation: \
            User: arn:aws:sts::123456789012:assumed-role/dev/me is not authorized to perform: ssm:DescribeInstanceInformation
            """
        let resolver = Self.answering("", exitCode: 254, stderr: stderr + "\n")
        await #expect(throws: TunnelCommandError.ssmLookupDenied(stderrTail: stderr)) {
            _ = try await Self.resolve(with: resolver)
        }
        #expect(TunnelCommandError.ssmLookupDenied(stderrTail: stderr).recoverySuggestion?
            .contains("ssm:DescribeInstanceInformation") == true)
    }

    @Test("any other CLI failure carries the end of what it printed")
    func otherFailureKeepsTheTail() async {
        let stderr = String(repeating: "x", count: 3_000) + "Unable to locate credentials."
        let resolver = Self.answering("", exitCode: 253, stderr: stderr)
        await #expect(throws: TunnelCommandError.ssmLookupFailed(
            tagKey: "Name",
            tagValue: "db-bastion",
            detail: String(stderr.suffix(2_000))
        )) {
            _ = try await Self.resolve(with: resolver)
        }
    }

    @Test("output that is not the CLI's JSON is a lookup failure, never an empty match")
    func unreadableOutput() async {
        await #expect(throws: TunnelCommandError.ssmLookupFailed(
            tagKey: "Name",
            tagValue: "db-bastion",
            detail: String(localized: "The AWS CLI printed output TablePro could not read.")
        )) {
            _ = try await Self.resolve(with: Self.answering("not json"))
        }
    }

    @Test("the region named in messages follows the CLI's order")
    func displayedRegionOrder() {
        let environment = ["AWS_REGION": "us-west-2", "AWS_DEFAULT_REGION": "us-east-1"]
        #expect(SSMTargetResolver.displayedRegion(preset: " eu-west-1 ", environment: environment) == "eu-west-1")
        #expect(SSMTargetResolver.displayedRegion(preset: "", environment: environment) == "us-west-2")
        #expect(SSMTargetResolver.displayedRegion(preset: "", environment: ["AWS_DEFAULT_REGION": "us-east-1"]) == "us-east-1")
        #expect(SSMTargetResolver.displayedRegion(preset: "", environment: [:]).isEmpty)
    }

    @Test("a lookup that outlives the connect deadline is stopped and reported as the timeout")
    func deadlineStopsTheLookup() async throws {
        let stopped = LockedBox(false)
        let resolver = SSMTargetResolver { _ in
            // A CLI that never answers: the stream yields nothing and ends only when the task is cancelled.
            var held: AsyncStream<Void>.Continuation?
            let silence = AsyncStream<Void> { held = $0 }
            for await _ in silence {}
            stopped.set(Task.isCancelled)
            held?.finish()
            throw CancellationError()
        }
        let deadline = ConnectionDeadline(configuredSeconds: 30, instant: ContinuousClock.now.advanced(by: .milliseconds(200)))

        let result = try #require(await BoundedCall.result(within: .seconds(5)) {
            await Task {
                try await resolver.resolve(Self.lookup, deadline: deadline, timeoutEndpoint: .tunnel("db.internal:5432"))
            }.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected the lookup to reach the deadline")
            return
        }
        #expect((error as? ConnectionTimeoutError) == ConnectionTimeoutError(
            endpoint: .tunnel("db.internal:5432"),
            configuredSeconds: 30
        ))
        #expect(stopped.value)
    }

    @Test("the lookup process hands back stdout and its exit status")
    func processCapturesOutput() async throws {
        let output = try await SSMLookupProcess.run(ProcessCommand(
            executable: URL(fileURLWithPath: "/bin/echo"),
            arguments: [#"{"InstanceInformationList":[]}"#],
            environment: [:]
        ))
        #expect(output.exitCode == 0)
        #expect(String(bytes: output.standardOutput, encoding: .utf8) == "{\"InstanceInformationList\":[]}\n")
    }

    // The group waits for the process child, so a process left running would hold the answer for 30 seconds.
    @Test("a lookup process still running at the deadline is stopped")
    func deadlineStopsTheProcess() async throws {
        let lookup = SSMTargetLookup(
            command: ProcessCommand(executable: URL(fileURLWithPath: "/bin/sleep"), arguments: ["30"], environment: [:]),
            tagKey: "Name",
            tagValue: "db-bastion",
            region: ""
        )
        let deadline = ConnectionDeadline(configuredSeconds: 30, instant: ContinuousClock.now.advanced(by: .milliseconds(300)))

        let result = try #require(await BoundedCall.result(within: .seconds(5)) {
            await Task {
                try await SSMTargetResolver().resolve(lookup, deadline: deadline, timeoutEndpoint: .tunnel("db.internal:5432"))
            }.result
        })
        guard case .failure(let error) = result else {
            Issue.record("Expected the lookup to reach the deadline")
            return
        }
        #expect(error is ConnectionTimeoutError)
    }
}

private final class LockedBox<Value: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: Value

    init(_ value: Value) {
        stored = value
    }

    var value: Value {
        lock.withLock { stored }
    }

    func set(_ value: Value) {
        lock.withLock { stored = value }
    }
}
