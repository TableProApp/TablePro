//
//  ClickHouseTimeText.swift
//  ClickHouseDriverPlugin
//

import Foundation
import RegexBuilder

// What is sent for the text of a date or a time. A server reads `20240105`, `2024-01-05 10:00 PM` or an offset by its
// release and its `cast_string_to_date_time_mode`, and some of them as another time. It reads `2024-01-05 10:00:00` and
// ten digits of seconds the same way everywhere (measured on 26.3 and 26.8 in both modes).
nonisolated enum ClickHouseTimeText: Equatable {
    case canonical(String)
    // `05 Jan 2024`, which the server's best-effort functions read, and its casts only from 26.5.
    case bestEffort(String)

    static func date(_ text: String, in range: ClosedRange<String>) -> String? {
        guard let written = Written(text), written.isMidnight, (written.offset ?? 0) == 0,
              written.isCalendarDay, range.contains(written.dayText) else { return nil }
        return written.dayText
    }

    init?(_ text: String, in moment: ClickHouseCellType.Moment) {
        if let count = Self.count(text) {
            guard Self.holds(count.seconds, moment),
                  let fraction = Self.fraction(count.fraction, moment) else { return nil }
            self = .canonical(String(format: "%010ld", count.seconds) + fraction)
            return
        }
        guard let written = Written(text) else {
            guard Self.isReadable(text, in: moment) else { return nil }
            self = .bestEffort(text)
            return
        }
        guard written.isCalendarDay, written.isClock, let fraction = Self.fraction(written.fraction, moment) else { return nil }
        if let offset = written.offset {
            let seconds = written.seconds - offset
            if Self.holds(seconds, moment) {
                self = .canonical(String(format: "%010ld", seconds) + fraction)
            } else if !moment.isSeconds, Self.isReadable(text, in: moment) {
                self = .bestEffort(text)
            } else {
                return nil
            }
            return
        }
        guard moment.days.contains(written.dayText), !moment.isSeconds || Self.holds(written, in: moment.zone) else { return nil }
        let clock = String(format: "%02d:%02d:%02d", written.hour, written.minute, written.second)
        self = .canonical("\(written.dayText) \(clock)\(fraction)")
    }

    // Nine or ten digits of seconds, or thirteen, sixteen or nineteen with the finer ones written on. Many files write 0
    // for a time that is not set.
    private static func count(_ text: String) -> (seconds: Int, fraction: Substring)? {
        let halves = text.split(separator: ".", maxSplits: 1, omittingEmptySubsequences: false)
        guard halves.allSatisfy({ isDigits($0) }), let digits = halves.first else { return nil }
        if text == "0" { return (0, "") }
        switch (digits.count, halves.count) {
        case (9...10, _): return Int(digits).map { ($0, halves.count > 1 ? halves[1] : "") }
        case (13, 1), (16, 1), (19, 1): return Int(digits.prefix(10)).map { ($0, digits.dropFirst(10)) }
        default: return nil
        }
    }

    private static func holds(_ seconds: Int, _ moment: ClickHouseCellType.Moment) -> Bool {
        (0...(moment.isSeconds ? Int(UInt32.max) : 9_999_999_999)).contains(seconds)
    }

    // A server whose zone the type does not name may still move a time on the first and the last day.
    private static func holds(_ written: Written, in zone: TimeZone?) -> Bool {
        guard let zone, [1_969, 1_970, 2_106].contains(written.year) else { return true }
        let offset = zone.secondsFromGMT(for: Date(timeIntervalSince1970: Double(written.seconds)))
        return (0...Int(UInt32.max)).contains(written.seconds - offset)
    }

    // A whole second is written with one too. Without it a server reads a time past 2299, or 9999, in UTC as the 1970s.
    private static func fraction(_ digits: Substring, _ moment: ClickHouseCellType.Moment) -> String? {
        let kept = digits.reversed().drop { $0 == "0" }.reversed()
        guard kept.count <= moment.fractionDigits else { return nil }
        return moment.fractionDigits == 0 ? "" : "." + (kept.isEmpty ? "0" : String(kept))
    }

    // A whole date in one of these shapes, and a clock after it. The server fills in what is missing (`2024` is January 1),
    // reads `1 2 2024` as 02:00, moves 25:00 to the next day and a year past the range to the end of it.
    private static func isReadable(_ text: String, in moment: ClickHouseCellType.Moment) -> Bool {
        // `Fri Jan  5 10:00:00 2024`
        if let parts = text.wholeMatch(of: #/([A-Za-z]{3} [A-Za-z]{3} +\d{1,2}) (\d{2}:\d{2}:\d{2}) (\d{4})/#)?.output {
            return isReadable("\(parts.1) \(parts.3) \(parts.2)", in: moment)
        }
        let worded = Regex {
            Optionally { weekdays; #/,? +/# }
            ChoiceOf {
                Regex { #/\d{1,2}[ \-]/#; months; #/[ \-]/# }
                Regex { months; #/ +\d{1,2},? +/# }
            }
            Capture(#/\d{4}/#)
        }.ignoresCase()
        let year: Substring
        let rest: Substring
        if let date = text.prefixMatch(of: worded) {
            (year, rest) = (date.output.1, text[date.range.upperBound...])
        } else if let date = text.prefixMatch(of: #/(\d{1,2})([\/.\-])(\d{1,2})\2(\d{4})/#) {
            // The server takes the day first, and a file that writes the month first looks the same.
            guard let first = Int(date.output.1), let second = Int(date.output.3),
                  first == second || max(first, second) > 12 else { return false }
            (year, rest) = (date.output.4, text[date.range.upperBound...])
        } else if let date = text.prefixMatch(of: #/(\d{4})([\/.\- ])\d{1,2}\2\d{1,2}/#) {
            (year, rest) = (date.output.1, text[date.range.upperBound...])
        } else {
            return false
        }
        guard let year = Int(year), let first = Int(moment.days.lowerBound.prefix(4)),
              let last = Int(moment.days.upperBound.prefix(4)),
              year > (moment.isSeconds ? 1_970 : first), year < last,
              !text[..<rest.startIndex].split(whereSeparator: { !$0.isNumber }).contains(where: { Int($0) == 0 }) else { return false }
        return rest.isEmpty || isReadableClock(rest, fractionDigits: moment.fractionDigits)
    }

    private static func isReadableClock(_ text: Substring, fractionDigits: Int) -> Bool {
        let shape = #/(?:T| +)(\d{1,2}:\d{2}(?::\d{2}(?:\.\d+)?)?)( ?[AaPp][Mm])?(?: ?(?:Z|UTC|GMT|[+\-](\d{1,2})(?::?(\d{2}))?))?/#
        guard let match = text.wholeMatch(of: shape) else { return false }
        let hours = match.output.3.flatMap { Int($0) } ?? 0
        let minutes = match.output.4.flatMap { Int($0) } ?? 0
        return hours < 24 && minutes < 60
            && ClickHouseCellValue.fitsClock(match.output.1, hours: match.output.2 == nil ? 0...23 : 1...12, fractionDigits: fractionDigits)
    }

    // 26.3 reads the first three letters of a month and skips the rest, so `marraskuu` is March.
    private static var months: Regex<Substring> {
        #/jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:tember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?/#
    }

    private static var weekdays: Regex<Substring> {
        #/mon(?:day)?|tue(?:sday)?|wed(?:nesday)?|thu(?:rsday)?|fri(?:day)?|sat(?:urday)?|sun(?:day)?/#
    }

    private static func isDigits(_ text: Substring) -> Bool {
        !text.isEmpty && text.utf8.allSatisfy { (0x30...0x39).contains($0) }
    }
}

// In a Variant or a Dynamic, where text need not be a time.
nonisolated extension ClickHouseTimeText {
    // A real day or time of this type, written as the server prints it.
    static func printed(_ text: String, _ type: ClickHouseCellType) -> String? {
        switch type.kind {
        case .date(let range):
            return text.wholeMatch(of: #/\d{4}-\d{2}-\d{2}/#) == nil ? nil : date(text, in: range)
        case .moment(let moment):
            guard text.wholeMatch(of: #/\d{4}-\d{2}-\d{2}(?: \d{2}:\d{2}:\d{2}(?:\.\d+)?)?/#) != nil,
                  case .canonical(let time) = ClickHouseTimeText(text, in: moment) else { return nil }
            return time
        default:
            return nil
        }
    }

    // The server makes it a Date, a DateTime or a DateTime64(9), and prints each as it was written.
    static func isPrintedByDynamic(_ text: String) -> Bool {
        guard let parts = text.wholeMatch(of: #/\d{4}-\d{2}-\d{2}( \d{2}:\d{2}:\d{2}(\.\d{9})?)?/#)?.output else { return false }
        let days = parts.1 == nil ? "1970-01-01"..."2149-06-06"
            : parts.2 == nil ? "1970-01-02"..."2106-02-06" : "1900-01-01"..."2262-04-10"
        return ClickHouseTimeText(text, in: ClickHouseCellType.Moment(days: days, fractionDigits: 9)) != nil
    }

    // The server takes any character between the numbers, `2024_02_30` too. It reads a Date with its year first, and a
    // DateTime from as little as `5` or `may`.
    static func mayBeTime(_ text: String, _ type: ClickHouseCellType) -> Bool {
        switch type.kind {
        case .date:
            text.wholeMatch(of: #/\d{4}(?:\D\d{1,2}\D\d{1,2}|\d{4})/#) != nil
        case .moment:
            if let date = text.prefixMatch(of: #/\d{4}(?:\D\d{1,2}){1,5}/#) {
                date.range.upperBound == text.endIndex || isMadeOfTimes(String(text[date.range.upperBound...]))
            } else {
                isMadeOfTimes(text) && (text.contains(where: \.isNumber) || text.contains(months.ignoresCase()))
            }
        default: false
        }
    }

    // For a Dynamic the server wants a whole day, `2024:02:30` or `1/5/24`, or a month in words. `555-123-4567` and
    // `12:34:56` are none.
    static func mayBeDay(_ text: String) -> Bool {
        guard isMadeOfTimes(text) else { return false }
        let numbers = text.split { !$0.isNumber }.map(\.count)
        if text.contains(months.ignoresCase()) { return numbers.count > 1 }
        let day = numbers.prefix(3)
        guard day.count == 3, day.allSatisfy({ [1, 2, 4].contains($0) }) else { return false }
        return text.contains { "-/".contains($0) } || (text.contains(":") && day.contains(4))
    }

    // `5 items` and `2024 budget` are not.
    private static func isMadeOfTimes(_ text: String) -> Bool {
        let shape = Regex {
            OneOrMore {
                ChoiceOf { months; weekdays; #/am|pm|utc|gmt|msk|msd|[tz]|[\d\s\-\/.:,+]/# }
            }
        }
        return text.utf8.count <= 100 && text.wholeMatch(of: shape.ignoresCase()) != nil
    }
}

nonisolated private extension ClickHouseTimeText {
    // `2024-01-05`, `2024/1/5` or `20240105`, a time after it, and an offset after that.
    struct Written {
        var year: Int
        var month: Int
        var day: Int
        var hour = 0
        var minute = 0
        var second = 0
        var fraction: Substring = ""
        var offset: Int?

        init?(_ text: String) {
            var reader = Reader(rest: text[...])
            guard let year = reader.number(4...4) else { return nil }
            let isSeparated = reader.take("-/. ")
            guard let month = reader.number(isSeparated ? 1...2 : 2...2), !isSeparated || reader.take("-/. "),
                  let day = reader.number(isSeparated ? 1...2 : 2...2) else { return nil }
            self.year = year
            self.month = month
            self.day = day
            if reader.rest.isEmpty { return }
            let isSpaced = reader.take("T") || reader.skipSpaces()
            guard isSpaced || (!isSeparated && reader.digitCount == 6), readClock(&reader) else { return nil }
            _ = reader.skipSpaces()
            guard reader.rest.isEmpty || readOffset(&reader) else { return nil }
        }

        private mutating func readClock(_ reader: inout Reader) -> Bool {
            let isCompact = reader.digitCount == 6
            guard let hour = reader.number(isCompact ? 2...2 : 1...2) else { return false }
            self.hour = hour
            guard isCompact || reader.take(":") else { return true }
            guard let minute = reader.number(1...2) else { return false }
            self.minute = minute
            guard isCompact || reader.take(":") else { return true }
            guard let second = reader.number(1...2) else { return false }
            self.second = second
            guard reader.take(".") else { return true }
            fraction = reader.digits()
            return !fraction.isEmpty
        }

        private mutating func readOffset(_ reader: inout Reader) -> Bool {
            if ["Z", "UTC", "GMT"].contains(reader.rest) {
                offset = 0
                return true
            }
            let isNegative = reader.rest.first == "-"
            guard reader.take("+-"), let hours = reader.number(1...2), hours < 24 else { return false }
            var minutes = 0
            if reader.take(":") || !reader.rest.isEmpty {
                guard let written = reader.number(2...2), written < 60 else { return false }
                minutes = written
            }
            offset = (hours * 60 + minutes) * (isNegative ? -60 : 60)
            return reader.rest.isEmpty
        }

        var dayText: String { String(format: "%04d-%02d-%02d", year, month, day) }

        var isMidnight: Bool { hour == 0 && minute == 0 && second == 0 && fraction.allSatisfy { $0 == "0" } }

        var isClock: Bool { hour < 24 && minute < 60 && second < 60 }

        var isCalendarDay: Bool { (1...12).contains(month) && (1...daysInMonth).contains(day) }

        private var daysInMonth: Int {
            switch month {
            case 2: (year.isMultiple(of: 4) && !year.isMultiple(of: 100)) || year.isMultiple(of: 400) ? 29 : 28
            case 4, 6, 9, 11: 30
            default: 31
            }
        }

        // Since 1970, with the clock read as UTC. Years start in March here, so that a leap day ends one.
        var seconds: Int {
            let years = month > 2 ? year : year - 1
            let days = years * 365 + years / 4 - years / 100 + years / 400
                + (153 * (month > 2 ? month - 3 : month + 9) + 2) / 5 + day - 1 - 719_468
            return ((days * 24 + hour) * 60 + minute) * 60 + second
        }
    }

    struct Reader {
        var rest: Substring

        var digitCount: Int { rest.utf8.prefix { (0x30...0x39).contains($0) }.count }

        mutating func digits(atMost limit: Int = .max) -> Substring {
            let digits = rest.prefix(min(digitCount, limit))
            rest = rest.dropFirst(digits.count)
            return digits
        }

        mutating func number(_ counts: ClosedRange<Int>) -> Int? {
            let digits = digits(atMost: counts.upperBound)
            return digits.count >= counts.lowerBound ? Int(digits) : nil
        }

        mutating func take(_ characters: String) -> Bool {
            guard let first = rest.first, characters.contains(first) else { return false }
            rest.removeFirst()
            return true
        }

        mutating func skipSpaces() -> Bool {
            let spaces = rest.prefix { $0 == " " }
            rest = rest.dropFirst(spaces.count)
            return !spaces.isEmpty
        }
    }
}
