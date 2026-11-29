//
//  SupportAskStoreTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
struct SupportAskStoreTests {
    /// UTC+7, so a UTC timestamp near midnight lands on a different local day than its UTC date.
    private let calendar: Calendar = {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(secondsFromGMT: 7 * 3_600) ?? .gmt
        return calendar
    }()

    private func date(_ text: String) throws -> Date {
        try #require(ISO8601DateFormatter().date(from: text))
    }

    @Test("A day counts once however often the app is used that day")
    func sameDayCountsOnce() throws {
        let suite = try EphemeralDefaults()
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        try store.recordUse(at: date("2026-11-02T01:00:00Z"))
        try store.recordUse(at: date("2026-11-02T09:30:00Z"))
        try store.recordUse(at: date("2026-11-02T16:59:00Z"))

        #expect(store.usageDays == 1)
    }

    @Test("Each new day of use adds one, however many days were skipped")
    func newDaysAdd() throws {
        let suite = try EphemeralDefaults()
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        try store.recordUse(at: date("2026-11-02T03:00:00Z"))
        try store.recordUse(at: date("2026-11-03T03:00:00Z"))
        try store.recordUse(at: date("2026-11-20T03:00:00Z"))

        #expect(store.usageDays == 3)
    }

    @Test("The day turns at local midnight, not at UTC midnight")
    func dayTurnsAtLocalMidnight() throws {
        let suite = try EphemeralDefaults()
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        // 23:59 and 00:01 local, both on 2 November in UTC.
        try store.recordUse(at: date("2026-11-02T16:59:00Z"))
        try store.recordUse(at: date("2026-11-02T17:01:00Z"))

        #expect(store.usageDays == 2)
    }

    @Test("Days, the last day and the latest ask are stored in the forms the previous stable reads")
    func storedInTheOldForms() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(4, forKey: SupportAskStore.Keys.usageDays)
        suite.defaults.set("2026-11-01", forKey: SupportAskStore.Keys.lastUsageDay)
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)
        let askedAt = try date("2026-11-01T20:00:00Z")

        store.recordUse(at: askedAt)
        store.recordQuery()
        store.recordAsk(at: askedAt)

        let defaults = suite.defaults
        #expect(defaults.object(forKey: SupportAskStore.Keys.usageDays) as? Int == 5)
        #expect(defaults.string(forKey: SupportAskStore.Keys.lastUsageDay) == "2026-11-02")
        #expect(defaults.object(forKey: SupportAskStore.Keys.lastAskedAt) as? Date == askedAt)
        #expect(defaults.object(forKey: SupportAskStore.Keys.completedQueries) as? Int == 1)
        #expect(defaults.stringArray(forKey: SupportAskStore.Keys.askedDays) == ["2026-11-02"])
        #expect(defaults.object(forKey: SupportAskStore.Keys.usageDaysAtLastAsk) as? Int == 5)
    }

    @Test("A day the previous stable already counted is not counted again")
    func dayCountedByTheOldFormCountsOnce() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(4, forKey: SupportAskStore.Keys.usageDays)
        suite.defaults.set("2026-11-02", forKey: SupportAskStore.Keys.lastUsageDay)
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        try store.recordUse(at: date("2026-11-02T03:00:00Z"))

        #expect(store.usageDays == 4)
    }

    @Test("An ask an earlier build recorded only as lastAskedAt reads as one asked day")
    func oldLastAskedAtIsOneAskedDay() throws {
        let suite = try EphemeralDefaults()
        try suite.defaults.set(date("2026-08-01T03:00:00Z"), forKey: SupportAskStore.Keys.lastAskedAt)
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        #expect(store.state.askedDays == [CalendarDay(year: 2026, month: 8, day: 1)])
    }

    @Test("An ask the previous stable made after a downgrade joins the asked days")
    func askAfterADowngradeJoinsTheList() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(["2026-05-01"], forKey: SupportAskStore.Keys.askedDays)
        try suite.defaults.set(date("2026-08-01T03:00:00Z"), forKey: SupportAskStore.Keys.lastAskedAt)
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        #expect(store.state.askedDays == [
            CalendarDay(year: 2026, month: 5, day: 1), CalendarDay(year: 2026, month: 8, day: 1)
        ])
    }

    @Test("A negative stored count starts again from the next day instead of trapping")
    func negativeCountIsClamped() throws {
        let suite = try EphemeralDefaults()
        suite.defaults.set(-3, forKey: SupportAskStore.Keys.usageDays)
        suite.defaults.set(-3, forKey: SupportAskStore.Keys.completedQueries)
        let store = SupportAskStore(defaults: suite.defaults, calendar: calendar)

        try store.recordUse(at: date("2026-11-02T03:00:00Z"))
        store.recordQuery()

        #expect(store.usageDays == 1)
        #expect(store.state.completedQueries == 1)
    }
}
