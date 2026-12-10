//
//  VersionHistoryFormatting.swift
//  TablePro
//

import Foundation

internal enum VersionHistoryFormatting {
    static func title(for entry: VersionHistoryEntry) -> String {
        if entry.isCurrent {
            return String(localized: "Current Version")
        }
        if let summary = entry.summary, !summary.isBlank {
            return summary
        }
        return dateText(for: entry) ?? String(localized: "Earlier Version")
    }

    static func subtitle(for entry: VersionHistoryEntry) -> String {
        var parts: [String] = []
        if entry.isCurrent, entry.hasUncommittedChanges {
            parts.append(String(localized: "Uncommitted changes"))
        }
        if let author = entry.author, !author.isBlank {
            parts.append(author)
        }
        let showsDateInTitle = !entry.isCurrent && (entry.summary ?? "").isBlank
        if !showsDateInTitle, let date = dateText(for: entry) {
            parts.append(date)
        }
        if let revision = entry.reference.shortRevision {
            parts.append(revision)
        }
        return parts.joined(separator: ", ")
    }

    // Under its day's section a row needs only the time: "Run" over "12:25", or "12:25" alone.
    static func rowTitle(for entry: VersionHistoryEntry) -> String {
        if entry.isCurrent {
            return String(localized: "Current Version")
        }
        if let summary = entry.summary, !summary.isBlank {
            return summary
        }
        return entry.date.map(timeText) ?? String(localized: "Earlier Version")
    }

    static func rowSubtitle(for entry: VersionHistoryEntry) -> String {
        var parts: [String] = []
        if entry.isCurrent, entry.hasUncommittedChanges {
            parts.append(String(localized: "Uncommitted changes"))
        }
        let showsTimeInTitle = !entry.isCurrent && (entry.summary ?? "").isBlank
        if !showsTimeInTitle, !entry.isCurrent, let date = entry.date {
            parts.append(timeText(date))
        }
        if let author = entry.author, !author.isBlank {
            parts.append(author)
        }
        return parts.joined(separator: ", ")
    }

    private static func timeText(_ date: Date) -> String {
        date.formatted(date: .omitted, time: .shortened)
    }

    struct DaySection: Equatable, Identifiable {
        let id: String
        let title: String?
        let entries: [VersionHistoryEntry]
    }

    // The current version on its own, then one section a day, newest first, as the list already runs: Today,
    // Yesterday, then the date.
    static func daySections(
        _ entries: [VersionHistoryEntry],
        now: Date = Date(),
        calendar: Calendar = .current
    ) -> [DaySection] {
        var sections: [DaySection] = []
        let current = entries.filter(\.isCurrent)
        if !current.isEmpty {
            sections.append(DaySection(id: "current", title: nil, entries: current))
        }
        var order: [Date] = []
        var byDay: [Date: [VersionHistoryEntry]] = [:]
        var undated: [VersionHistoryEntry] = []
        for entry in entries where !entry.isCurrent {
            guard let date = entry.date else {
                undated.append(entry)
                continue
            }
            let day = calendar.startOfDay(for: date)
            if byDay[day] == nil { order.append(day) }
            byDay[day, default: []].append(entry)
        }
        for day in order {
            sections.append(DaySection(id: "\(day.timeIntervalSinceReferenceDate)", title: dayTitle(day, now: now, calendar: calendar), entries: byDay[day] ?? []))
        }
        if !undated.isEmpty {
            sections.append(DaySection(id: "undated", title: String(localized: "Earlier"), entries: undated))
        }
        return sections
    }

    static func dayTitle(_ day: Date, now: Date, calendar: Calendar) -> String {
        if calendar.isDate(day, inSameDayAs: now) { return String(localized: "Today") }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now), calendar.isDate(day, inSameDayAs: yesterday) {
            return String(localized: "Yesterday")
        }
        return day.formatted(date: .abbreviated, time: .omitted)
    }

    static func shortLabel(for entry: VersionHistoryEntry) -> String {
        if entry.isCurrent {
            return String(localized: "Current Version")
        }
        if let revision = entry.reference.shortRevision {
            return revision
        }
        return dateText(for: entry) ?? String(localized: "Earlier Version")
    }

    static func accessibilityLabel(for entry: VersionHistoryEntry) -> String {
        let subtitle = subtitle(for: entry)
        guard !subtitle.isEmpty else { return title(for: entry) }
        return String(format: String(localized: "%@, %@"), title(for: entry), subtitle)
    }

    static func noticeText(_ notice: VersionHistoryNotice) -> String {
        switch notice {
        case .keepsLatestVersions(let count):
            return String(format: String(localized: "Keeps the last %d versions on this Mac."), count)
        case .showsLatestCommits(let count):
            return String(format: String(localized: "Showing the %d most recent commits."), count)
        case .keepsRecentVersions(let count, let days):
            return String(
                format: String(localized: "Keeps up to %1$d versions from the last %2$d days on this Mac."),
                count,
                days
            )
        }
    }

    // The Revert To menu lists only past versions, so each row leads with its date.
    static func menuTitle(for entry: VersionHistoryEntry) -> String {
        guard let date = dateText(for: entry) else { return title(for: entry) }
        guard let summary = entry.summary, !summary.isBlank else { return date }
        return String(format: String(localized: "%1$@ (%2$@)"), date, summary)
    }

    private static func dateText(for entry: VersionHistoryEntry) -> String? {
        entry.date?.formatted(date: .abbreviated, time: .shortened)
    }
}
