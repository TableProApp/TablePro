//
//  SSMTargetResolver.swift
//  TablePro
//

import Darwin
import Foundation
import os
import TableProProcess

struct SSMManagedNode: Equatable, Sendable {
    let instanceId: String
    let pingStatus: String
    let resourceType: String
    let lastPing: Date?

    var isOnlineEC2Instance: Bool {
        pingStatus == "Online" && resourceType == "EC2Instance"
    }

    var statusDescription: String {
        resourceType == "EC2Instance"
            ? "\(instanceId) (\(pingStatus))"
            : "\(instanceId) (\(pingStatus), \(resourceType))"
    }
}

struct SSMTargetLookup: Equatable, Sendable {
    let command: ProcessCommand
    let tagKey: String
    let tagValue: String
    // Only for messages: the CLI picks the region itself from the same flags and environment.
    let region: String
}

struct SSMLookupOutput: Equatable, Sendable {
    let exitCode: Int32
    let standardOutput: Data
    let standardError: String
}

// The preset's own `aws`, so the lookup signs in as the session will, with profile kinds the app's signer refuses.
struct SSMTargetResolver: Sendable {
    typealias Run = @Sendable (ProcessCommand) async throws -> SSMLookupOutput

    private static let logger = Logger(subsystem: "com.TablePro", category: "SSMTargetResolver")
    private static let stderrTailLimit = 2_000

    private let run: Run

    init(run: @escaping Run = { try await SSMLookupProcess.run($0) }) {
        self.run = run
    }

    func resolve(
        _ lookup: SSMTargetLookup,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> String {
        try deadline.check(endpoint: timeoutEndpoint)
        let output = try await runBounded(lookup.command, deadline: deadline, timeoutEndpoint: timeoutEndpoint)
        let nodes = try Self.nodes(from: output, lookup: lookup)
        let instanceId = try Self.target(among: nodes, lookup: lookup)
        let online = nodes.filter(\.isOnlineEC2Instance).count
        Self.logger.info(
            "SSM tag \(lookup.tagKey, privacy: .private) = \(lookup.tagValue, privacy: .private): using \(instanceId, privacy: .public) of \(online) online"
        )
        return instanceId
    }

    // The CLI's own precedence after `--region`: AWS_REGION, then AWS_DEFAULT_REGION, then the profile's.
    static func displayedRegion(preset: String, environment: [String: String]) -> String {
        let named = preset.trimmingCharacters(in: .whitespacesAndNewlines)
        if !named.isEmpty { return named }
        for name in ["AWS_REGION", "AWS_DEFAULT_REGION"] {
            if let value = environment[name]?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty {
                return value
            }
        }
        return ""
    }

    static func nodes(from output: SSMLookupOutput, lookup: SSMTargetLookup) throws -> [SSMManagedNode] {
        guard output.exitCode == 0 else {
            throw failure(stderr: output.standardError, lookup: lookup)
        }
        do {
            return try parseNodes(output.standardOutput)
        } catch {
            throw TunnelCommandError.ssmLookupFailed(
                tagKey: lookup.tagKey,
                tagValue: lookup.tagValue,
                detail: String(localized: "The AWS CLI printed output TablePro could not read.")
            )
        }
    }

    static func parseNodes(_ json: Data) throws -> [SSMManagedNode] {
        try JSONDecoder().decode(DescribeInstanceInformationOutput.self, from: json).nodes.map {
            SSMManagedNode(
                instanceId: $0.instanceId,
                pingStatus: $0.pingStatus ?? "",
                resourceType: $0.resourceType ?? "",
                lastPing: $0.lastPing?.date
            )
        }
    }

    // An Auto Scaling group or HA pair shares a tag, so one is picked: freshest ping, then lowest id, stable across calls.
    static func pick(from nodes: [SSMManagedNode]) -> SSMManagedNode? {
        nodes.filter(\.isOnlineEC2Instance).min { lhs, rhs in
            let left = lhs.lastPing ?? .distantPast
            let right = rhs.lastPing ?? .distantPast
            return left != right ? left > right : lhs.instanceId < rhs.instanceId
        }
    }

    static func target(among nodes: [SSMManagedNode], lookup: SSMTargetLookup) throws -> String {
        if let picked = pick(from: nodes) {
            return picked.instanceId
        }
        guard !nodes.isEmpty else {
            throw TunnelCommandError.ssmTargetNotFound(
                tagKey: lookup.tagKey,
                tagValue: lookup.tagValue,
                region: lookup.region
            )
        }
        throw TunnelCommandError.ssmTargetOffline(tagKey: lookup.tagKey, tagValue: lookup.tagValue, nodes: nodes)
    }

    static func failure(stderr: String, lookup: SSMTargetLookup) -> TunnelCommandError {
        let tail = String(stderr.trimmingCharacters(in: .whitespacesAndNewlines).suffix(stderrTailLimit))
        if tail.contains("AccessDenied") || tail.contains("is not authorized to perform") {
            return .ssmLookupDenied(stderrTail: tail)
        }
        return .ssmLookupFailed(tagKey: lookup.tagKey, tagValue: lookup.tagValue, detail: tail)
    }

    // The deadline child returning first cancels the run, which stops the process before the group returns.
    private func runBounded(
        _ command: ProcessCommand,
        deadline: ConnectionDeadline,
        timeoutEndpoint: ConnectionTimeoutEndpoint
    ) async throws -> SSMLookupOutput {
        let run = self.run
        return try await withThrowingTaskGroup(of: SSMLookupOutput?.self) { group in
            group.addTask { try await run(command) }
            group.addTask {
                try await Task.sleep(for: deadline.remainingDuration)
                return nil
            }
            defer { group.cancelAll() }
            guard let first = try await group.next(), let output = first else {
                throw deadline.timeoutError(for: timeoutEndpoint)
            }
            return output
        }
    }
}

// `LastPingDateTime` is ISO 8601 from CLI v2, epoch seconds from v1 or with `cli_timestamp_format = wire`.
private struct DescribeInstanceInformationOutput: Decodable {
    let nodes: [Node]

    private enum CodingKeys: String, CodingKey {
        case nodes = "InstanceInformationList"
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        nodes = try container.decodeIfPresent([Node].self, forKey: .nodes) ?? []
    }

    struct Node: Decodable {
        let instanceId: String
        let pingStatus: String?
        let resourceType: String?
        let lastPing: PingTime?

        private enum CodingKeys: String, CodingKey {
            case instanceId = "InstanceId"
            case pingStatus = "PingStatus"
            case resourceType = "ResourceType"
            case lastPing = "LastPingDateTime"
        }
    }

    struct PingTime: Decodable {
        let date: Date?

        init(from decoder: Decoder) throws {
            let container = try decoder.singleValueContainer()
            if let seconds = try? container.decode(Double.self) {
                date = Date(timeIntervalSince1970: seconds)
            } else if let text = try? container.decode(String.self) {
                date = Double(text).map(Date.init(timeIntervalSince1970:)) ?? Self.isoDate(text)
            } else {
                date = nil
            }
        }

        // ISO8601DateFormatter takes three fraction digits at most, so the fraction is read apart.
        private static func isoDate(_ text: String) -> Date? {
            var whole = text
            var fraction: TimeInterval = 0
            if let dot = text.firstIndex(of: ".") {
                let digitsStart = text.index(after: dot)
                let digitsEnd = text[digitsStart...].firstIndex { !($0.isASCII && $0.isNumber) } ?? text.endIndex
                fraction = Double("0." + text[digitsStart..<digitsEnd]) ?? 0
                whole = String(text[..<dot]) + String(text[digitsEnd...])
            }
            return ISO8601DateFormatter().date(from: whole)?.addingTimeInterval(fraction)
        }
    }
}

// Separate pipes: the answer is JSON on stdout, and a warning on stderr must not land inside it.
enum SSMLookupProcess {
    private static let forcedStopGrace = Duration.seconds(2)

    static func run(_ command: ProcessCommand) async throws -> SSMLookupOutput {
        try Task.checkCancellation()
        let process = try ProcessLauncher.process(for: command)
        let outputPipe = Pipe()
        let errorPipe = Pipe()
        process.standardOutput = outputPipe
        process.standardError = errorPipe

        let output = OSAllocatedUnfairLock(initialState: Data())
        let errors = OSAllocatedUnfairLock(initialState: Data())
        // Read while it runs: a child that fills a pipe never exits.
        let outputReader = PipeReader(outputPipe.fileHandleForReading)
        let errorReader = PipeReader(errorPipe.fileHandleForReading)
        outputReader.start { chunk in output.withLock { $0.append(chunk) } }
        errorReader.start { chunk in errors.withLock { $0.append(chunk) } }

        let exit = LookupExit()
        process.terminationHandler = { _ in exit.finish() }
        do {
            try process.run()
        } catch {
            process.terminationHandler = nil
            outputReader.stop()
            errorReader.stop()
            throw TunnelCommandError.executableNotFound(command.executable.path)
        }
        try? outputPipe.fileHandleForWriting.close()
        try? errorPipe.fileHandleForWriting.close()

        let stopper = LookupStopper(process: process, grace: forcedStopGrace)
        await withTaskCancellationHandler {
            await exit.wait()
        } onCancel: {
            stopper.stop()
        }
        outputReader.stop(drainingUpTo: DescriptorRead.pipeCapacity)
        errorReader.stop(drainingUpTo: DescriptorRead.pipeCapacity)

        try Task.checkCancellation()
        return SSMLookupOutput(
            exitCode: process.terminationStatus,
            standardOutput: output.withLock { $0 },
            standardError: String(bytes: errors.withLock { $0 }, encoding: .utf8) ?? ""
        )
    }
}

private final class LookupExit: @unchecked Sendable {
    private let lock = NSLock()
    private var finished = false
    private var continuation: CheckedContinuation<Void, Never>?

    func finish() {
        let waiting = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            finished = true
            defer { continuation = nil }
            return continuation
        }
        waiting?.resume()
    }

    func wait() async {
        await withCheckedContinuation { (waiter: CheckedContinuation<Void, Never>) in
            let alreadyFinished = lock.withLock { () -> Bool in
                if !finished { continuation = waiter }
                return finished
            }
            if alreadyFinished { waiter.resume() }
        }
    }
}

// The process group, as the tunnel's own runner stops it, and SIGKILL for one that ignores SIGTERM.
private final class LookupStopper: @unchecked Sendable {
    private let process: Process
    private let grace: Duration
    private let lock = NSLock()
    private var stopped = false

    init(process: Process, grace: Duration) {
        self.process = process
        self.grace = grace
    }

    func stop() {
        let first = lock.withLock { () -> Bool in
            defer { stopped = true }
            return !stopped
        }
        guard first, process.isRunning else { return }
        let pid = process.processIdentifier
        guard pid > 1 else {
            process.terminate()
            return
        }
        if kill(-pid, SIGTERM) != 0 {
            process.terminate()
        }
        Task.detached { [process, grace] in
            try? await Task.sleep(for: grace)
            if process.isRunning {
                kill(-pid, SIGKILL)
            }
        }
    }
}
