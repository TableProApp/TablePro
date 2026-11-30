//
//  SupportAskStore.swift
//  TablePro
//

import Foundation
import TableProFFI

/// What the Mac keeps of the license ask: the distinct local days TablePro was in use, the
/// queries that finished without an error, and the days it asked. The core decides every change
/// and whether an ask is due; this reads and writes the whole state around each call.
///
/// Everything stays in this Mac's defaults and is never sent anywhere. The day count, the last
/// day as `yyyy-MM-dd` and `lastAskedAt` as a Date are what the previous stable reads, so a
/// downgrade neither loses the count, counts a day twice, nor asks again at once.
@MainActor
internal final class SupportAskStore {
    static let shared = SupportAskStore(defaults: AppStorageEnvironment.shared.defaults)

    enum Keys {
        static let usageDays = "com.TablePro.support.usageDays"
        static let lastUsageDay = "com.TablePro.support.lastUsageDay"
        // The latest ask.
        static let lastAskedAt = "com.TablePro.support.lastAskedAt"
        static let completedQueries = "com.TablePro.support.completedQueries"
        // `yyyy-MM-dd`, oldest first.
        static let askedDays = "com.TablePro.support.askedDays"
        static let usageDaysAtLastAsk = "com.TablePro.support.usageDaysAtLastAsk"
    }

    private let defaults: UserDefaults
    private let calendar: Calendar

    init(defaults: UserDefaults, calendar: Calendar = .autoupdatingCurrent) {
        self.defaults = defaults
        self.calendar = calendar
    }

    var state: SupportAskStateInfo {
        // Clamped: a negative count someone wrote by hand would trap the conversion.
        SupportAskStateInfo(
            usageDays: UInt32(clamping: defaults.integer(forKey: Keys.usageDays)),
            lastUsageDay: defaults.string(forKey: Keys.lastUsageDay).flatMap(CalendarDay.init(stamp:)),
            completedQueries: UInt32(clamping: defaults.integer(forKey: Keys.completedQueries)),
            askedDays: askedDays(),
            usageDaysAtLastAsk: UInt32(clamping: defaults.integer(forKey: Keys.usageDaysAtLastAsk))
        )
    }

    var usageDays: Int {
        Int(state.usageDays)
    }

    func recordUse(at date: Date) {
        let old = state
        write(supportAskRecordedUse(state: old, today: CalendarDay(date, in: calendar)), over: old)
    }

    func recordQuery() {
        let old = state
        write(supportAskRecordedQuery(state: old), over: old)
    }

    // Recorded as the ask shows, so quitting while it shows still counts as an ask.
    func recordAsk(at date: Date) {
        let old = state
        let new = supportAskRecordedAsk(state: old, today: CalendarDay(date, in: calendar))
        guard new != old else { return }
        write(new, over: old)
        defaults.set(date, forKey: Keys.lastAskedAt)
    }

    func isDue(hasPaid: Bool, at date: Date) -> Bool {
        supportAskIsDue(state: state, hasPaid: hasPaid, today: CalendarDay(date, in: calendar))
    }

    // An earlier build kept only `lastAskedAt`, and the previous stable still writes it after a
    // downgrade; a day it names past the list is an ask this list has not seen.
    private func askedDays() -> [CalendarDay] {
        var days = (defaults.stringArray(forKey: Keys.askedDays) ?? []).compactMap(CalendarDay.init(stamp:))
        if let lastAskedAt = defaults.object(forKey: Keys.lastAskedAt) as? Date {
            let day = CalendarDay(lastAskedAt, in: calendar)
            if days.last.map({ $0.isBefore(day) }) ?? true {
                days.append(day)
            }
        }
        return days
    }

    private func write(_ new: SupportAskStateInfo, over old: SupportAskStateInfo) {
        guard new != old else { return }
        defaults.set(Int(new.usageDays), forKey: Keys.usageDays)
        if let lastUsageDay = new.lastUsageDay {
            defaults.set(lastUsageDay.stamp, forKey: Keys.lastUsageDay)
        }
        defaults.set(Int(new.completedQueries), forKey: Keys.completedQueries)
        defaults.set(new.askedDays.map(\.stamp), forKey: Keys.askedDays)
        defaults.set(Int(new.usageDaysAtLastAsk), forKey: Keys.usageDaysAtLastAsk)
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

    func isBefore(_ other: CalendarDay) -> Bool {
        (year, month, day) < (other.year, other.month, other.day)
    }
}
