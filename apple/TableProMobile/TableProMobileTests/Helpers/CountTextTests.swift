import Foundation
@testable import TableProMobile
import Testing

@MainActor
struct CountTextTests {
    private let english = Locale(identifier: "en_US")
    private let german = Locale(identifier: "de_DE")

    @Test("One row is singular, and more follow the locale's digits")
    func rowsAreCounted() {
        #expect(CountText.rows(1) == String(localized: "1 row"))
        #expect(CountText.rows(1_200) == "\(1_200.formatted()) rows")
        #expect(CountText.rows(1, of: 1) == "1 of 1 row")
        #expect(CountText.statements(1) == "1 statement")
        #expect(CountText.statements(1, of: 1) == "1 of 1 statement")
        #expect(CountText.rowsAffected(1) == "1 row affected")
        #expect(CountText.rows(1, took: 0.003).hasPrefix("1 row in "))
    }

    @Test("A badge is compact in the reader's language")
    func compactCounts() {
        #expect(CountText.compact(950, locale: english) == "950")
        #expect(CountText.compact(1_234, locale: english) == "1.2K")
        #expect(CountText.compact(1_234_567, locale: english) == "1.2M")
        #expect(CountText.compact(1_234_567, locale: german).hasPrefix("1,2"))
    }

    @Test("A run's time takes the unit that fits it")
    func durations() {
        #expect(CountText.duration(0.003, locale: english) == "3ms")
        #expect(CountText.duration(0.9996, locale: english) == "1.0s")
        #expect(CountText.duration(1.2345, locale: english) == "1.2s")
        #expect(CountText.duration(65.4, locale: english) == "1m 5s")
        #expect(CountText.duration(1.2345, locale: german).hasPrefix("1,2"))
    }

    @Test("The last tenth before a minute rounds up to the minute, and a clock that went back reads zero")
    func elapsedEdges() {
        #expect(CountText.elapsed(59.96, locale: english) == "1m")
        #expect(CountText.elapsed(0.4, locale: english) == "0.4s")
        #expect(CountText.elapsed(-2, locale: english) == "0.0s")
    }

    @Test("A transfer of one row or one statement is singular")
    func transferCounts() {
        var progress = TransferProgress(stage: .running)
        progress.completedUnits = 1
        #expect(TransferProgressText.counts(progress) == CountText.rows(1))
        progress.totalUnits = 1
        #expect(TransferProgressText.counts(progress) == "1 of 1 row")
        #expect(TransferBackgroundRun.subtitle(for: progress) == "1 of 1 row")
    }

    @Test("The other counted lines are singular for one")
    func singularLines() {
        #expect(QueryResultsExport.shownRowsDetail(1) == "Exports the 1 row shown.")
        #expect(QueryResultsExport.shownRowsDetail(3) == "Exports the 3 rows shown.")
        #expect(RowCard.moreColumns(1) == "+1 more column")
        #expect(RowCard.moreColumns(4) == "+4 more columns")
    }
}
