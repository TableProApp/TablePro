//
//  DateEditingServiceTests.swift
//  TableProTests
//
//  Tests for writing edited date/time values back in the shape they arrived in,
//  preserving fractional seconds and timezone offsets. The grammar that reads them
//  is DatabaseDateParser, covered by DatabaseDateParserTests.
//

import Foundation
import Testing

@testable import TablePro

struct DateEditingServiceTests {
    @Test("MySQL datetime round-trips unchanged")
    func mysqlDatetimeRoundTrip() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15 09:30:00"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15 09:30:00")
    }

    @Test("ISO 8601 T separator is preserved")
    func isoSeparatorPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15T09:30:00"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15T09:30:00")
    }

    @Test("UTC Z suffix round-trips")
    func zuluRoundTrip() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15T09:30:00Z"))
        #expect(parsed.timeZone.secondsFromGMT() == 0)
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15T09:30:00Z")
    }

    @Test("timezone offset is preserved verbatim")
    func offsetPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15T09:30:00+05:30"))
        #expect(parsed.timeZone.secondsFromGMT() == 19_800)
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15T09:30:00+05:30")
    }

    @Test("two-digit timezone offset is preserved")
    func shortOffsetPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15 09:30:00+00"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15 09:30:00+00")
    }

    @Test("fractional seconds are preserved")
    func fractionalSecondsPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15 09:30:00.123456"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15 09:30:00.123456")
    }

    @Test("fractional seconds and offset preserved together")
    func fractionAndOffsetPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15T09:30:00.123456+05:30"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15T09:30:00.123456+05:30")
    }

    @Test("date-only round-trips without a time component")
    func dateOnlyRoundTrip() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15"))
        #expect(parsed.layout.hasTime == false)
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "2024-03-15")
    }

    @Test("time-only round-trips without a date component")
    func timeOnlyRoundTrip() throws {
        let parsed = try #require(DatabaseDateParser.parse("09:30:45"))
        #expect(parsed.layout.hasDate == false)
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "09:30:45")
    }

    @Test("time-only fractional seconds are preserved")
    func timeOnlyFractionPreserved() throws {
        let parsed = try #require(DatabaseDateParser.parse("09:30:45.5"))
        #expect(DateEditingService.string(from: parsed.date, like: parsed) == "09:30:45.5")
    }

    @Test("advancing the date keeps fractional seconds")
    func editKeepsFraction() throws {
        let parsed = try #require(DatabaseDateParser.parse("2024-03-15 09:30:00.123456"))
        let nextDay = parsed.date.addingTimeInterval(86_400)
        #expect(DateEditingService.string(from: nextDay, like: parsed) == "2024-03-16 09:30:00.123456")
    }

    @Test("editing the time updates hour, minute, and second")
    func editUpdatesTime() throws {
        let original = try #require(DatabaseDateParser.parse("2024-03-15 09:30:45"))
        let edited = try #require(DatabaseDateParser.parse("2024-03-15 10:15:05"))
        #expect(DateEditingService.string(from: edited.date, like: original) == "2024-03-15 10:15:05")
    }

    @Test("null, empty, and whitespace parse to nil")
    func nullParsesToNil() {
        #expect(DatabaseDateParser.parse(nil) == nil)
        #expect(DatabaseDateParser.parse("") == nil)
        #expect(DatabaseDateParser.parse("   ") == nil)
    }

    @Test("unparseable values parse to nil")
    func unparseableParsesToNil() {
        #expect(DatabaseDateParser.parse("not a date") == nil)
        #expect(DatabaseDateParser.parse("2024") == nil)
        #expect(DatabaseDateParser.parse("Z") == nil)
    }

    /// `defaultString` writes the reader's own wall clock, so the instant it is handed has to be
    /// built in the reader's zone. Reading it off a parsed naive value would build it in GMT and
    /// the assertion would only hold on a UTC host.
    private static func readerLocalInstant() throws -> Date {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        return try #require(
            calendar.date(from: DateComponents(year: 2_024, month: 3, day: 15, hour: 9, minute: 30, second: 45))
        )
    }

    @Test("default string for a date column emits date only")
    func defaultDateString() throws {
        let instant = try Self.readerLocalInstant()
        #expect(DateEditingService.defaultString(from: instant, columnType: .date(rawType: "DATE")) == "2024-03-15")
    }

    @Test("default string for a timestamp column emits date and time")
    func defaultTimestampString() throws {
        let instant = try Self.readerLocalInstant()
        let value = DateEditingService.defaultString(from: instant, columnType: .timestamp(rawType: "TIMESTAMP"))
        #expect(value == "2024-03-15 09:30:45")
    }

    @Test("default string for a time column emits time only")
    func defaultTimeString() throws {
        let instant = try Self.readerLocalInstant()
        let value = DateEditingService.defaultString(from: instant, columnType: .timestamp(rawType: "TIME"))
        #expect(value == "09:30:45")
    }

    @Test("date column edits date components only")
    func componentsForDate() {
        #expect(DateEditingService.components(for: .date(rawType: "DATE")) == .dateOnly)
    }

    @Test("time column edits time components only")
    func componentsForTime() {
        #expect(DateEditingService.components(for: .timestamp(rawType: "TIME")) == .timeOnly)
    }

    @Test("time column with precision edits time components only")
    func componentsForTimeWithPrecision() {
        #expect(DateEditingService.components(for: .timestamp(rawType: "TIME(6)")) == .timeOnly)
    }

    @Test("timestamp column edits date and time components")
    func componentsForTimestamp() {
        #expect(DateEditingService.components(for: .timestamp(rawType: "TIMESTAMP")) == .dateAndTime)
    }

    @Test("an empty cell writes the user's own wall clock, not the UTC one")
    func defaultStringUsesTheGivenZone() throws {
        let plusSeven = try #require(TimeZone(secondsFromGMT: 7 * 3_600))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = plusSeven
        let earlyMorning = try #require(
            calendar.date(from: DateComponents(year: 2_024, month: 3, day: 15, hour: 6, minute: 0, second: 0))
        )

        let written = DateEditingService.defaultString(
            from: earlyMorning,
            columnType: .timestamp(rawType: "TIMESTAMP"),
            timeZone: plusSeven
        )
        #expect(written == "2024-03-15 06:00:00")
    }

    @Test("a date column picked just after local midnight keeps the local day")
    func defaultDateStringDoesNotSlipToThePreviousDay() throws {
        let plusSeven = try #require(TimeZone(secondsFromGMT: 7 * 3_600))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = plusSeven
        let justAfterMidnight = try #require(
            calendar.date(from: DateComponents(year: 2_024, month: 3, day: 15, hour: 0, minute: 30, second: 0))
        )

        let written = DateEditingService.defaultString(
            from: justAfterMidnight,
            columnType: .date(rawType: "DATE"),
            timeZone: plusSeven
        )
        #expect(written == "2024-03-15")
        #expect(DateEditingService.defaultString(
            from: justAfterMidnight,
            columnType: .date(rawType: "DATE"),
            timeZone: .gmt
        ) == "2024-03-14")
    }

    // PostgreSQL reads a timestamptz written with no offset in the session's zone, not the zone it was picked in.
    @Test("A new value for a column that stores a zone carries the offset it was picked in")
    func defaultStringCarriesTheOffset() throws {
        let zone = try #require(TimeZone(secondsFromGMT: 7 * 3_600))
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        let instant = try #require(calendar.date(from: DateComponents(year: 2_026, month: 12, day: 10, hour: 16, minute: 30)))
        #expect(DateEditingService.defaultString(from: instant, columnType: .timestamp(rawType: "timestamptz"), timeZone: zone)
            == "2026-12-10 16:30:00+07:00")
        #expect(DateEditingService.defaultString(
            from: instant,
            columnType: .timestamp(rawType: "timestamp with time zone"),
            timeZone: zone
        ) == "2026-12-10 16:30:00+07:00")
        #expect(DateEditingService.defaultString(from: instant, columnType: .timestamp(rawType: "timestamp"), timeZone: zone)
            == "2026-12-10 16:30:00")
        let west = try #require(TimeZone(secondsFromGMT: -(3 * 3_600 + 30 * 60)))
        #expect(DateEditingService.offsetSuffix(for: west, at: instant) == "-03:30")
    }
}
