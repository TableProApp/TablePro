//
//  UsageDayCounter.swift
//  TablePro
//

import Foundation
import TableProFFI

/// Counts the distinct local days TablePro was in use, so the license ask can tell someone trying
/// the app from someone who has made it part of their week.
///
/// The core counts, so every app counts a day the same way; the count stays in this Mac's
/// defaults and is never sent anywhere. The keys and the `yyyy-MM-dd` day are what the previous
/// stable reads, so a downgrade neither loses the count nor counts a day twice.
@MainActor
internal final class UsageDayCounter {
    static let shared = UsageDayCounter(defaults: AppStorageEnvironment.shared.defaults)

    enum Keys {
        static let days = "com.TablePro.support.usageDays"
        static let lastDay = "com.TablePro.support.lastUsageDay"
    }

    private let defaults: UserDefaults
    private let calendar: Calendar

    init(defaults: UserDefaults, calendar: Calendar = .autoupdatingCurrent) {
        self.defaults = defaults
        self.calendar = calendar
    }

    var days: Int {
        defaults.integer(forKey: Keys.days)
    }

    func recordUse(at date: Date) {
        // Clamped: a negative count someone wrote by hand would trap the conversion.
        let stored = UsageDaysInfo(
            count: UInt32(clamping: days),
            lastDay: defaults.string(forKey: Keys.lastDay).flatMap(CalendarDay.init(stamp:))
        )
        let recorded = usageDaysRecorded(usage: stored, today: CalendarDay(date, in: calendar))
        guard recorded != stored, let lastDay = recorded.lastDay else { return }
        defaults.set(lastDay.stamp, forKey: Keys.lastDay)
        defaults.set(Int(recorded.count), forKey: Keys.days)
    }
}

extension CalendarDay {
    /// The local date, which is the day the person lived, not the UTC one. The core counts days on the
    /// Gregorian calendar, so the person's calendar gives only the time zone: a Buddhist, Hebrew or
    /// Islamic date would read as another day, or as none.
    init(_ date: Date, in calendar: Calendar) {
        var gregorian = Calendar(identifier: .gregorian)
        gregorian.timeZone = calendar.timeZone
        let parts = gregorian.dateComponents([.year, .month, .day], from: date)
        self.init(
            year: Int32(clamping: parts.year ?? 0),
            month: UInt32(clamping: parts.month ?? 0),
            day: UInt32(clamping: parts.day ?? 0)
        )
    }

    /// Reads the stored `yyyy-MM-dd` form; nil for anything else, which the core reads as no day.
    init?(stamp: String) {
        let parts = stamp.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3,
              let year = Int32(parts[0]),
              let month = UInt32(parts[1]),
              let day = UInt32(parts[2]) else { return nil }
        self.init(year: year, month: month, day: day)
    }

    var stamp: String {
        String(format: "%04d-%02d-%02d", Int(year), Int(month), Int(day))
    }
}
