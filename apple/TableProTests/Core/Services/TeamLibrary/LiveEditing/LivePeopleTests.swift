//
//  LivePeopleTests.swift
//  TableProTests
//

import AppKit
@testable import TablePro
import TableProFFI
import TableProTestSupport
import Testing

@MainActor
struct LivePeopleTests {
    @Test("The status names up to two people, and counts the rest")
    func here() {
        #expect(LiveQueryText.here([]) == "Nobody else is here")
        #expect(LiveQueryText.here(["Ana"]) == "Ana is here")
        #expect(LiveQueryText.here(["Ana", "Bo"]) == "Ana and Bo are here")
        #expect(LiveQueryText.here(["Ana", "Bo", "Cy", "Di"]) == "Ana and 3 others are here")
    }

    @Test("Somebody on two devices is one person")
    func once() {
        let people = [
            FakeLiveEditing.person("ana"), FakeLiveEditing.person("ana", session: "s2"), FakeLiveEditing.person("bo", session: "s3")
        ]
        #expect(LivePeople.once(people).map(\.account) == ["ana", "bo"])
    }

    @Test("The first look says who is here, a change is said, and the next waits its ten seconds")
    func announces() async throws {
        var said: [String] = []
        let clock = ManualClock()
        let announcer = LivePeopleAnnouncer(clock: clock) { said.append($0) }
        let tab = UUID()
        announcer.follow(["a": "Ana"], phase: .together, in: tab)
        #expect(said == ["Ana is here"])
        announcer.follow(["a": "Ana", "b": "Bo"], phase: .together, in: tab)
        #expect(said.last == "Bo joined")
        announcer.follow(["b": "Bo"], phase: .together, in: tab)
        announcer.follow(["b": "Bo", "c": "Cy"], phase: .together, in: tab)
        #expect(said.count == 2)
        await clock.waitUntilSleeping()
        clock.advance(by: LivePeopleAnnouncer.interval)
        try await waitUntil { said.count == 3 }
        #expect(said.last == "Cy joined and Ana left")
    }

    @Test("Going offline and being together again is said, and nobody leaves while offline")
    func stands() {
        var said: [String] = []
        let announcer = LivePeopleAnnouncer(clock: ManualClock()) { said.append($0) }
        let tab = UUID()
        announcer.follow([:], phase: .catchingUp, in: tab)
        #expect(said.isEmpty)
        announcer.follow(["b": "Bo"], phase: .together, in: tab)
        announcer.follow(["b": "Bo"], phase: .offline, in: tab)
        announcer.follow([:], phase: .offline, in: tab)
        announcer.follow([:], phase: .catchingUp, in: tab)
        announcer.follow([:], phase: .together, in: tab)
        #expect(said == ["Bo is here", "You're offline. Your text stays in this tab.", "Nobody else is here"])
    }

    @Test("Each color is readable on a light and on a dark background")
    func contrast() {
        func ratio(_ a: NSColor, _ b: NSColor) -> CGFloat {
            let (light, dark) = (max(a.relativeLuminance, b.relativeLuminance), min(a.relativeLuminance, b.relativeLuminance))
            return (light + 0.05) / (dark + 0.05)
        }
        for index in UInt8(0) ..< 8 {
            #expect(ratio(LivePeopleColors.color(index, on: .white), .white) >= 4.5, "light \(index)")
            let dark = NSColor(srgbRed: 0.16, green: 0.16, blue: 0.18, alpha: 1)
            #expect(ratio(LivePeopleColors.color(index, on: dark), dark) >= 4.5, "dark \(index)")
        }
        #expect(Set(LivePeopleColors.onLight).count == 8)
        #expect(Set(LivePeopleColors.onDark).count == 8)
    }

    @Test("A selection over lines covers each line once")
    func rects() {
        let (first, last) = (CGRect(x: 40, y: 0, width: 0, height: 10), CGRect(x: 30, y: 30, width: 0, height: 10))
        #expect(LiveCursorOverlay.selectionRects(from: first, to: last, left: 10, right: 100) == [
            CGRect(x: 40, y: 0, width: 60, height: 10), CGRect(x: 10, y: 10, width: 90, height: 20), CGRect(x: 10, y: 30, width: 20, height: 10)
        ])
        let end = CGRect(x: 70, y: 0, width: 0, height: 10)
        #expect(LiveCursorOverlay.selectionRects(from: first, to: end, left: 10, right: 100) == [CGRect(x: 40, y: 0, width: 30, height: 10)])
    }
}
