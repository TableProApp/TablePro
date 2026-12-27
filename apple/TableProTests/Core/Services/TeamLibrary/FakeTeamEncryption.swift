//
//  FakeTeamEncryption.swift
//  TableProTests
//

import Foundation
import os
@testable import TablePro
import TableProFFI

// A team's encryption as the core would answer it: what each call was asked, and what it answers.
final class FakeTeamEncryption: @unchecked Sendable {
    enum Call: Equatable {
        case check
        case turnOn(acknowledged: [String])
        case resume
        case pause
        case answer([TeamItemAnswer])
        case listSendAgain
        case sendAgain([String])
        case removeUnreadable
        case createKeys
    }

    struct State {
        var statuses: [String: TeamEncryptionStatus] = [:]
        var keyStop = TeamKeyStop.needsConfirmation
        var check = TeamEncryptionFixtures.check()
        // The check the server gives once it found the last one out of date.
        var nextCheck: TeamEncryptionCheck?
        var progress: TeamEncryptionProgress?
        // Thrown by the next Turn On calls, one each.
        var turnOnRefusals: [CoreError] = []
        // Thrown by the next Create Team Keys calls, one each.
        var createKeysRefusals: [CoreError] = []
        // What the next answer leaves the conversion at.
        var afterAnswer: TeamEncryptionProgress?
        var itemsToSendAgain: [TeamEncryptionItem] = []
        var sendAgainAnswer = TeamPublishInfo(edits: 1, conflicts: 0, unsent: 0, problem: nil)
        var removesUnreadable = true
        var restartLoss = TeamRestartLoss(localItems: 0, newerOnServer: 0, onlyOnServer: 0)
        // A failure per call name, thrown until it is cleared.
        var failures: [String: CoreError] = [:]
        var calls: [Call] = []
    }

    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    var calls: [Call] { read(\.calls) }

    func update(_ change: (inout State) -> Void) {
        state.withLockUnchecked { change(&$0) }
    }

    func read<Value>(_ value: (State) -> Value) -> Value {
        state.withLockUnchecked { value($0) }
    }

    @discardableResult
    fileprivate func take<Value>(_ name: String, _ call: Call? = nil, _ value: (inout State) throws -> Value) throws -> Value {
        try state.withLockUnchecked { state in
            if let call { state.calls.append(call) }
            if let failure = state.failures[name] { throw failure }
            return try value(&state)
        }
    }
}

enum TeamEncryptionFixtures {
    static func status(
        _ state: TeamEncryptionState?,
        access: TeamLibraryAccess? = .ready,
        unreadable: Int = 0,
        waiting: Int = 0
    ) -> TeamEncryptionStatus {
        TeamEncryptionStatus(state: state, access: access, unreadableItems: unreadable, waitingItems: waiting)
    }

    static func check(
        state: TeamEncryptionState = .off(requiredAfter: nil),
        items: Int = 3,
        blockers: [TeamEncryptionCheck.Blocker] = [],
        people: [TeamEncryptionCheck.Person] = [],
        soleHolder: Bool = false
    ) -> TeamEncryptionCheck {
        TeamEncryptionCheck(state: state, itemCount: items, blockers: blockers, people: people, isSoleHolder: soleHolder)
    }

    static func person(
        _ account: String,
        name: String? = nil,
        email: String? = nil,
        isYou: Bool = false,
        reasons: [TeamEncryptionCheck.Reason] = [.noKeys],
        devices: [TeamEncryptionCheck.Device] = []
    ) -> TeamEncryptionCheck.Person {
        TeamEncryptionCheck.Person(account: account, name: name, email: email, isYou: isYou, reasons: reasons, devices: devices)
    }

    static func device(
        _ name: String?,
        platform: String? = "macos",
        appVersion: String? = "0.88.0"
    ) -> TeamEncryptionCheck.Device {
        TeamEncryptionCheck.Device(id: "dev_1", name: name, platform: platform, appVersion: appVersion, lastSeen: nil)
    }

    static func progress(
        _ phase: TeamEncryptionProgress.Phase,
        done: Int = 1,
        total: Int = 3,
        undecided: [TeamItemToDecide] = []
    ) -> TeamEncryptionProgress {
        TeamEncryptionProgress(phase: phase, done: done, total: total, undecided: undecided)
    }

    static func item(
        _ id: String,
        digest: String = "d1",
        kind: TeamLibraryKindTag? = .query,
        name: String? = "Orders",
        connection: TeamItemToDecide.Connection? = nil,
        query: String? = "select 1",
        others: [TeamItemToDecide.Member] = [],
        reason: TeamItemToDecide.Reason = .changed,
        destinationChanged: Bool = false
    ) -> TeamItemToDecide {
        TeamItemToDecide(
            record: TeamItemToDecide.Record(kindName: "library_query", id: id),
            kind: kind,
            digest: digest,
            name: name,
            connection: connection,
            query: query,
            others: others,
            reason: reason,
            destinationChanged: destinationChanged
        )
    }
}

extension FakeTeamLibraryEngine {
    func encryptionStatus(of team: TeamLibraryTeamInfo) -> TeamEncryptionStatus {
        encryption.read { $0.statuses[team.teamId] ?? .unknown }
    }

    func keyStop(team: String) async throws -> TeamKeyStop {
        try encryption.take("keyStop") { $0.keyStop }
    }

    func checkEncryption(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionCheck {
        try check(owner)
        try signedIn()
        return try encryption.take("check", .check) { $0.check }
    }

    func turnOnEncryption(
        owner: TeamLibraryOwnerArg,
        team: String,
        acknowledging accounts: [String]
    ) async throws -> TeamEncryptionProgress {
        try check(owner)
        try signedIn()
        return try encryption.take("turnOn", .turnOn(acknowledged: accounts)) { state in
            guard state.turnOnRefusals.isEmpty else {
                if let next = state.nextCheck { state.check = next }
                throw state.turnOnRefusals.removeFirst()
            }
            let started = state.progress ?? TeamEncryptionFixtures.progress(.converting, done: 0)
            state.progress = started
            if !started.phase.leftItemsInTheClear {
                state.statuses[team] = TeamEncryptionFixtures.status(started.phase == .done ? .sealed : .sealing)
            }
            return started
        }
    }

    func resumeEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress {
        try check(owner)
        return try encryption.take("resume", .resume) { state in
            let resumed = TeamEncryptionFixtures.progress(.converting)
            state.progress = resumed
            return resumed
        }
    }

    func pauseEncrypting(owner: TeamLibraryOwnerArg, team: String) async throws {
        try check(owner)
        try encryption.take("pause", .pause) { $0.progress = TeamEncryptionFixtures.progress(.paused) }
    }

    func encryptionProgress(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamEncryptionProgress? {
        try check(owner)
        return try encryption.take("progress") { $0.progress }
    }

    func answer(owner: TeamLibraryOwnerArg, team: String, _ answers: [TeamItemAnswer]) async throws -> TeamEncryptionProgress {
        try check(owner)
        return try encryption.take("answer", .answer(answers)) { state in
            let next = state.afterAnswer ?? TeamEncryptionFixtures.progress(.converting)
            state.progress = next
            return next
        }
    }

    func itemsToSendAgain(owner: TeamLibraryOwnerArg, team: String) async throws -> [TeamEncryptionItem] {
        try check(owner)
        return try encryption.take("itemsToSendAgain", .listSendAgain) { $0.itemsToSendAgain }
    }

    func sendAgain(owner: TeamLibraryOwnerArg, team: String, items: [TeamEncryptionItem]) async throws -> TeamPublishInfo {
        try check(owner)
        return try encryption.take("sendAgain", .sendAgain(items.map { $0.id })) { state in
            if state.sendAgainAnswer.unsent == 0 {
                state.itemsToSendAgain.removeAll { items.contains($0) }
            }
            return state.sendAgainAnswer
        }
    }

    func restartLoss(owner: TeamLibraryOwnerArg, team: String) async throws -> TeamRestartLoss {
        try check(owner)
        return try encryption.take("restartLoss") { $0.restartLoss }
    }

    func removeUnreadableItems(owner: TeamLibraryOwnerArg, team: String) async throws -> Int {
        try check(owner)
        return try encryption.take("removeUnreadable", .removeUnreadable) { state in
            let removed = state.removesUnreadable ? state.statuses[team]?.unreadableItems ?? 0 : 0
            state.statuses[team]?.unreadableItems -= removed
            return removed
        }
    }

    func createTeamKeys(team: String) async throws {
        try signedIn()
        try encryption.take("createKeys", .createKeys) { state in
            guard state.createKeysRefusals.isEmpty else { throw state.createKeysRefusals.removeFirst() }
            state.statuses[team]?.access = .ready
        }
    }
}
