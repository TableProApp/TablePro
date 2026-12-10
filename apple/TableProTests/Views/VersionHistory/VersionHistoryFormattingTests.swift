//
//  VersionHistoryFormattingTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import Testing

struct VersionHistoryFormattingTests {
    @Test("A commit's subtitle separates the author and the revision with a comma")
    func commitSubtitleUsesComma() {
        let entry = VersionHistoryEntry(
            reference: .gitRevision(commit: "abcdef1234", path: "report.sql"),
            summary: "Fix totals",
            author: "Ada"
        )

        #expect(VersionHistoryFormatting.subtitle(for: entry) == "Ada, abcdef1")
        #expect(VersionHistoryFormatting.rowSubtitle(for: entry) == "Ada")
    }

    @Test("The current version's subtitle puts uncommitted changes first, then the author")
    func currentSubtitleUsesComma() {
        let entry = VersionHistoryEntry(reference: .current, author: "Ada", hasUncommittedChanges: true)
        let expected = "\(String(localized: "Uncommitted changes")), Ada"

        #expect(VersionHistoryFormatting.subtitle(for: entry) == expected)
        #expect(VersionHistoryFormatting.rowSubtitle(for: entry) == expected)
    }
}

struct VersionHistoryDaySectionTests {
    private let calendar: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC") ?? .current
        return calendar
    }()

    @Test("The current version stands alone, then one section a day, Today and Yesterday by name")
    func sectionsByDay() throws {
        let now = try #require(calendar.date(from: DateComponents(year: 2026, month: 12, day: 10, hour: 15)))
        let earlierToday = try #require(calendar.date(byAdding: .hour, value: -2, to: now))
        let yesterday = try #require(calendar.date(byAdding: .day, value: -1, to: now))
        let older = try #require(calendar.date(byAdding: .day, value: -5, to: now))
        let entries = [
            VersionHistoryEntry(reference: .current),
            VersionHistoryEntry(reference: .tabVersion(id: 1), summary: "Run", date: earlierToday),
            VersionHistoryEntry(reference: .tabVersion(id: 2), summary: "Run", date: yesterday),
            VersionHistoryEntry(reference: .tabVersion(id: 3), date: older)
        ]

        let sections = VersionHistoryFormatting.daySections(entries, now: now, calendar: calendar)

        #expect(sections.map(\.title) == [nil, String(localized: "Today"), String(localized: "Yesterday"),
                                          older.formatted(date: .abbreviated, time: .omitted)])
        #expect(sections.map(\.entries.count) == [1, 1, 1, 1])
    }

    @Test("Under its day a row shows its time: Run over the time, or the time alone")
    func rowsShowTheirTime() throws {
        let date = try #require(calendar.date(from: DateComponents(year: 2026, month: 12, day: 10, hour: 12, minute: 25)))
        let run = VersionHistoryEntry(reference: .tabVersion(id: 1), summary: "Run", date: date)
        let autosave = VersionHistoryEntry(reference: .tabVersion(id: 2), date: date)
        let time = date.formatted(date: .omitted, time: .shortened)

        #expect(VersionHistoryFormatting.rowTitle(for: run) == "Run")
        #expect(VersionHistoryFormatting.rowSubtitle(for: run) == time)
        #expect(VersionHistoryFormatting.rowTitle(for: autosave) == time)
        #expect(VersionHistoryFormatting.rowSubtitle(for: autosave).isEmpty)
    }
}
