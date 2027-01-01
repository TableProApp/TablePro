//
//  LivePeopleAnnouncer.swift
//  TablePro
//

import Foundation
import TableProFFI

// Tells VoiceOver who came and went, at most once in ten seconds, and never over something else.
@MainActor
internal final class LivePeopleAnnouncer {
    static let interval: Duration = .seconds(10)

    private let post: @MainActor (String) -> Void
    private let clock: any Clock<Duration>
    private var said: [UUID: [String: String]] = [:]
    private var now: [UUID: [String: String]] = [:]
    private var waiting: Task<Void, Never>?

    init(
        clock: any Clock<Duration> = ContinuousClock(),
        post: @escaping @MainActor (String) -> Void = { AccessibilityAnnouncement.post($0, isQuiet: true) }
    ) {
        self.clock = clock
        self.post = post
    }

    // `people` by account, with their names. The first call for a tab only says who was here before.
    func follow(_ people: [String: String], in tabId: UUID) {
        now[tabId] = people
        guard said[tabId] != nil else {
            said[tabId] = people
            return
        }
        guard waiting == nil else { return }
        guard sayChanges() else { return }
        waiting = Task { @MainActor [weak self, clock] in
            while (try? await clock.sleep(for: Self.interval)) != nil {
                guard let self, sayChanges() else { break }
            }
            self?.waiting = nil
        }
    }

    func forget(_ tabId: UUID) {
        now[tabId] = nil
        said[tabId] = nil
    }

    private func sayChanges() -> Bool {
        var sentences: [String] = []
        for (tabId, people) in now {
            let before = said[tabId] ?? [:]
            let joined = people.filter { before[$0.key] == nil }.values.sorted()
            let left = before.filter { people[$0.key] == nil }.values.sorted()
            if !joined.isEmpty { sentences.append(LiveQueryText.joined(joined)) }
            if !left.isEmpty { sentences.append(LiveQueryText.left(left)) }
            said[tabId] = people
        }
        guard !sentences.isEmpty else { return false }
        post(sentences.formatted(.list(type: .and)))
        return true
    }
}
