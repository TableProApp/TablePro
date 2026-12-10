//
//  DateEditingService.swift
//  TablePro
//
//  Writes an edited date/time value back in the shape it arrived in. The grammar that recognises
//  that shape belongs to DatabaseDateParser; this is only the write side. Distinct from
//  DateFormattingService, which formats for display using the user's locale and format preference.
//

import Foundation

/// Which fields a temporal column offers. The editor asks it to decide which steppers to show and
/// which parts to write back; the grid asks it to pick a pattern and to decide whether an offset
/// belongs on the rendered text. One vocabulary, because two would have to agree.
///
/// The raw values key the display formatter's cache, so a value formatted for one column shape is
/// never served to another.
enum TemporalComponents: String {
    case dateOnly = "d"
    case timeOnly = "t"
    case dateAndTime = "dt"
}

enum DateEditingService {
    /// `offered` is the set of fields the editor actually showed, which comes from the column type
    /// rather than from the text. They disagree whenever a column typed `DATETIME` holds a date-only
    /// value, which SQLite allows and which MySQL produces for a zero time. Writing back only what
    /// the old text spelled then dropped the time the user had just entered, and because the result
    /// equalled the stored value the commit was discarded as a no-op: no error, no dirty marker.
    static func string(
        from date: Date,
        like parsed: ParsedTemporalValue,
        offered: TemporalComponents? = nil
    ) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = parsed.timeZone
        let components = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)
        let layout = parsed.layout

        let datePart = dateString(from: components)
        let timePart = timeString(from: components) + (layout.fractionalSeconds ?? "")

        let writesDate = layout.hasDate || offered == .dateOnly || offered == .dateAndTime
        let writesTime = layout.hasTime || offered == .timeOnly || offered == .dateAndTime

        let separator = layout.dateTimeSeparator.isEmpty ? " " : layout.dateTimeSeparator
        var result: String
        switch (writesDate, writesTime) {
        case (true, true): result = datePart + separator + timePart
        case (true, false): result = datePart
        default: result = timePart
        }
        if let suffix = layout.timeZoneSuffix {
            result += suffix
        }
        return result
    }

    /// An empty cell has no spelling to imitate, so the value is written in the user's own zone.
    /// Reading the picked instant in GMT instead wrote the UTC wall clock, which is the user's
    /// clock shifted by their offset and, for the hours after local midnight, the previous day.
    static func defaultString(from date: Date, columnType: ColumnType, timeZone: TimeZone = defaultTimeZone) -> String {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = timeZone
        let components = calendar.dateComponents([.year, .month, .day, .hour, .minute, .second], from: date)

        let offset = columnType.storesTimeZone ? offsetSuffix(for: timeZone, at: date) : ""
        if case .date = columnType {
            return dateString(from: components)
        }
        if columnType.isTimeOnly {
            return timeString(from: components) + offset
        }
        return dateString(from: components) + " " + timeString(from: components) + offset
    }

    // "+07:00": without it the server reads the wall clock in its session zone, not the zone it was picked in.
    static func offsetSuffix(for timeZone: TimeZone, at date: Date) -> String {
        let seconds = timeZone.secondsFromGMT(for: date)
        let minutes = abs(seconds) / 60
        return String(format: "%@%02d:%02d", seconds < 0 ? "-" : "+", minutes / 60, minutes % 60)
    }

    /// The zone the picker opens in when the cell holds no value to read one from.
    static var defaultTimeZone: TimeZone { .current }

    static func components(for columnType: ColumnType) -> TemporalComponents {
        if case .date = columnType { return .dateOnly }
        if columnType.isTimeOnly { return .timeOnly }
        return .dateAndTime
    }

    private static func dateString(from components: DateComponents) -> String {
        String(format: "%04d-%02d-%02d", components.year ?? 0, components.month ?? 0, components.day ?? 0)
    }

    private static func timeString(from components: DateComponents) -> String {
        String(format: "%02d:%02d:%02d", components.hour ?? 0, components.minute ?? 0, components.second ?? 0)
    }
}
