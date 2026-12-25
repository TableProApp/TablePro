import Foundation

// Counts and times on screen, in the words and digits of the person's language. A file or SQL never goes through here.
nonisolated enum CountText {
    // One key for one and one for more: `String(localized:)` does not apply inflection markup.
    static func rows(_ count: Int) -> String {
        count == 1 ? String(localized: "1 row") : plural(String(localized: "%lld rows"), count)
    }

    static func rows(_ count: Int, of total: Int) -> String {
        total == 1
            ? String(format: String(localized: "%@ of 1 row"), count.formatted())
            : String(format: String(localized: "%1$@ of %2$@ rows"), count.formatted(), total.formatted())
    }

    static func statements(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 statement")
            : String(format: String(localized: "%@ statements"), count.formatted())
    }

    static func statements(_ count: Int, of total: Int) -> String {
        total == 1
            ? String(format: String(localized: "%@ of 1 statement"), count.formatted())
            : String(format: String(localized: "%1$@ of %2$@ statements"), count.formatted(), total.formatted())
    }

    static func rowsAffected(_ count: Int) -> String {
        count == 1 ? String(localized: "1 row affected") : plural(String(localized: "%lld rows affected"), count)
    }

    static func rows(_ count: Int, took seconds: TimeInterval) -> String {
        count == 1
            ? String(format: String(localized: "1 row in %@"), duration(seconds))
            : String.localizedStringWithFormat(String(localized: "%lld rows in %@"), count, duration(seconds))
    }

    static func plural(_ format: String, _ count: Int) -> String {
        String.localizedStringWithFormat(format, count)
    }

    // A badge beside a name: "1.2K".
    static func compact(_ count: Int, locale: Locale = .current) -> String {
        count.formatted(.number.notation(.compactName).locale(locale))
    }

    // How long a finished run took: "430μs", "12ms", "3.4s", "1m 5s".
    static func duration(_ seconds: TimeInterval, locale: Locale = .current) -> String {
        let microseconds = (max(0, seconds) * 1_000_000).rounded()
        if microseconds < 1_000 {
            return Duration.microseconds(microseconds)
                .formatted(.units(allowed: [.microseconds], width: .narrow).locale(locale))
        }
        let milliseconds = (microseconds / 1_000).rounded()
        if milliseconds < 1_000 {
            return Duration.milliseconds(milliseconds)
                .formatted(.units(allowed: [.milliseconds], width: .narrow).locale(locale))
        }
        return elapsed(seconds, locale: locale)
    }

    // A running clock keeps to seconds, so its unit does not change in the first second.
    static func elapsed(_ seconds: TimeInterval, locale: Locale = .current) -> String {
        let tenths = (max(0, seconds) * 10).rounded() / 10
        guard tenths >= 60 else {
            return Duration.seconds(tenths).formatted(
                .units(allowed: [.seconds], width: .narrow, fractionalPart: .show(length: 1)).locale(locale)
            )
        }
        return Duration.seconds(tenths.rounded()).formatted(
            .units(allowed: [.hours, .minutes, .seconds], width: .narrow).locale(locale)
        )
    }
}
