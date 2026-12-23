import Foundation
@testable import TablePro
import Testing

struct QueryInsightsSelectionTests {
    private static func group(_ hash: Int64, _ query: String) -> QueryInsightsGroup {
        QueryInsightsGroup(
            fingerprintHash: hash,
            representativeQuery: query,
            normalizedQuery: query,
            databaseType: .postgresql,
            callCount: 3,
            failureCount: 1,
            totalDuration: 1,
            maxDuration: 1,
            totalRows: 0,
            statementType: .select,
            latestErrorMessage: nil
        )
    }

    private static let snapshot = QueryInsightsSnapshot(
        totals: .empty,
        mostRun: [group(1, "SELECT 1"), group(2, "SELECT 2")],
        slowest: [group(2, "SELECT 2 -- slowest run")],
        regressions: [QueryInsightsRegression(
            fingerprintHash: 1,
            representativeQuery: "SELECT 1 -- slower now",
            normalizedQuery: "SELECT 1",
            databaseType: .postgresql,
            recentCallCount: 10,
            priorCallCount: 10,
            recentMeanDuration: 2,
            priorMeanDuration: 1
        )],
        failures: [],
        activity: [],
        granularity: .daily
    )

    @Test("A selected row opens and copies the statement of its own panel")
    func rowNamesItsPanel() {
        #expect(Self.snapshot.query(for: QueryInsightsRowID(panel: .mostRun, fingerprintHash: 2)) == "SELECT 2")
        #expect(Self.snapshot.query(for: QueryInsightsRowID(panel: .slowest, fingerprintHash: 2)) == "SELECT 2 -- slowest run")
        #expect(Self.snapshot.query(for: QueryInsightsRowID(panel: .regressions, fingerprintHash: 1)) == "SELECT 1 -- slower now")
    }

    @Test("A query that leads two panels is two rows, so selecting one leaves the other")
    func sameQueryInTwoPanels() {
        let mostRun = Self.snapshot.mostRun.map { QueryInsightsRow(panel: .mostRun, query: $0).id }
        let slowest = Self.snapshot.slowest.map { QueryInsightsRow(panel: .slowest, query: $0).id }

        #expect(Set(mostRun + slowest).count == mostRun.count + slowest.count)
    }

    @Test("A row a refresh dropped has no statement, so nothing opens")
    func droppedRow() {
        #expect(Self.snapshot.query(for: QueryInsightsRowID(panel: .failures, fingerprintHash: 1)) == nil)
        #expect(Self.snapshot.query(for: QueryInsightsRowID(panel: .mostRun, fingerprintHash: 9)) == nil)
    }
}
