//
//  DatabaseWriteRejectionDiagnosisTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct FakeDriverError: PluginDriverError {
    let pluginErrorMessage: String
    let pluginErrorCode: Int?
    let pluginSqlState: String?
}

private struct PlainError: Error, LocalizedError {
    var errorDescription: String? { "Something else went wrong" }
}

struct DatabaseWriteRejectionDiagnosisTests {
    @Test("MySQL 1792 in a read-only transaction is recognised by its portable SQLSTATE")
    func recognisesMySQLReadOnlyTransaction() {
        let error = FakeDriverError(
            pluginErrorMessage: "Cannot execute statement in a READ ONLY transaction.",
            pluginErrorCode: 1_792,
            pluginSqlState: "25006"
        )

        #expect(DatabaseWriteRejectionDiagnosis.classify(error) != nil)
    }

    @Test("PostgreSQL uses the same SQLSTATE and is recognised without a native code")
    func recognisesPostgresReadOnlyTransaction() {
        let error = FakeDriverError(
            pluginErrorMessage: "cannot execute UPDATE in a read-only transaction",
            pluginErrorCode: nil,
            pluginSqlState: "25006"
        )

        #expect(DatabaseWriteRejectionDiagnosis.classify(error) != nil)
    }

    @Test("Server-level read-only codes report HY000 and are matched on the native code")
    func recognisesServerLevelReadOnlyCodes() {
        for code in [1_290, 1_836, 1_874] {
            let error = FakeDriverError(
                pluginErrorMessage: "The MySQL server is running with the --read-only option",
                pluginErrorCode: code,
                pluginSqlState: "HY000"
            )

            #expect(DatabaseWriteRejectionDiagnosis.classify(error) != nil)
        }
    }

    @Test("An unrelated driver error is not diagnosed as read-only")
    func ignoresUnrelatedDriverError() {
        let error = FakeDriverError(
            pluginErrorMessage: "You have an error in your SQL syntax",
            pluginErrorCode: 1_064,
            pluginSqlState: "42000"
        )

        #expect(DatabaseWriteRejectionDiagnosis.classify(error) == nil)
    }

    @Test("An error that is not a driver error is not diagnosed")
    func ignoresNonDriverError() {
        #expect(DatabaseWriteRejectionDiagnosis.classify(PlainError()) == nil)
    }

    @Test("The recovery suggestion blames the server and clears TablePro's Safe Mode")
    func recoverySuggestionNamesTheServer() throws {
        let error = FakeDriverError(
            pluginErrorMessage: "Cannot execute statement in a READ ONLY transaction.",
            pluginErrorCode: 1_792,
            pluginSqlState: "25006"
        )

        let diagnosis = try #require(DatabaseWriteRejectionDiagnosis.classify(error))
        let suggestion = try #require(diagnosis.recoverySuggestion)

        #expect(suggestion.contains("Safe Mode"))
        #expect(suggestion.contains("Cannot execute statement in a READ ONLY transaction."))
        #expect(diagnosis.errorDescription?.isEmpty == false)
    }

    @Test("Formatting a read-only rejection replaces the raw driver string")
    func formattedReplacesRawDriverString() {
        let error = FakeDriverError(
            pluginErrorMessage: "Cannot execute statement in a READ ONLY transaction.",
            pluginErrorCode: 1_792,
            pluginSqlState: "25006"
        )

        let formatted = DatabaseWriteRejectionDiagnosis.formatted(error)

        #expect(formatted.contains("Safe Mode"))
        #expect(!formatted.hasPrefix("[1792]"))
    }

    @Test("Formatting any other error falls back to its own description")
    func formattedFallsBackForOtherErrors() {
        #expect(DatabaseWriteRejectionDiagnosis.formatted(PlainError()) == "Something else went wrong")
    }
}

// A failed save shows in the tab's notice bar, so the text carries what the alert used to: the database's words first.
struct SaveFailureTextTests {
    @Test("A driver error keeps the database's own text and adds nothing")
    func driverErrorKeepsTheServerText() {
        let error = FakeDriverError(
            pluginErrorMessage: "NOT NULL constraint failed: Customer.Email",
            pluginErrorCode: 19,
            pluginSqlState: nil
        )
        let failure = SaveFailureText(error)

        #expect(failure.message == error.localizedDescription)
        #expect(failure.recoverySuggestion == nil)
        #expect(failure.noticeText == error.localizedDescription)
    }

    @Test("A read-only rejection carries its explanation and the server's text into the notice")
    func readOnlyRejectionCarriesItsSuggestion() throws {
        let error = FakeDriverError(
            pluginErrorMessage: "Cannot execute statement in a READ ONLY transaction.",
            pluginErrorCode: 1_792,
            pluginSqlState: "25006"
        )
        let failure = SaveFailureText(error)
        let suggestion = try #require(failure.recoverySuggestion)

        #expect(failure.noticeText == "\(failure.message)\n\n\(suggestion)")
        #expect(failure.noticeText.contains("Cannot execute statement in a READ ONLY transaction."))
    }

    @Test("A write the app refused before sending keeps its suggestion, which only the alert showed before")
    func dataWriteErrorKeepsItsSuggestion() {
        let error = DataWriteError.statementGenerationFailed("orders")
        let failure = SaveFailureText(error)

        #expect(failure.message == error.errorDescription)
        #expect(failure.recoverySuggestion == error.recoverySuggestion)
        #expect(failure.noticeText.hasPrefix(failure.message))
        #expect(!failure.wroteRows)
    }

    // These rows can't be taken back by the save, so the alert stays for them alone.
    @Test("A statement that already wrote extra rows says so, in its own transaction or none")
    func extraRowsWrittenAreMarked() {
        let unrecoverable = SaveFailureText(DataWriteError.tooManyRowsAffectedUnrecoverable(table: "t", expected: 1, actual: 2))
        let inTransaction = SaveFailureText(DataWriteError.tooManyRowsAffectedInSessionTransaction(table: "t", expected: 1, actual: 2))
        let rolledBack = SaveFailureText(DataWriteError.tooManyRowsAffected(table: "t", expected: 1, actual: 2))

        #expect(unrecoverable.wroteRows)
        #expect(inTransaction.wroteRows)
        #expect(!rolledBack.wroteRows)
    }
}
