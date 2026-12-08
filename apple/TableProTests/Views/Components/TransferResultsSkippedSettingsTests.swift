import Foundation
import Testing

@testable import TablePro

struct TransferResultsSkippedSettingsTests {
    @Test("No note when nothing was skipped")
    func noSettings() {
        #expect(TransferResults.skippedSettingsNote([]) == nil)
    }

    @Test("One setting is named on its own")
    func oneSetting() {
        let note = TransferResults.skippedSettingsNote(["transaction_timeout"])
        #expect(note?.contains("transaction_timeout") == true)
    }

    @Test("Every setting is named, however many there are")
    func severalSettings() {
        let settings = [
            "lock_timeout", "idle_in_transaction_session_timeout", "transaction_timeout",
            "row_security", "default_table_access_method"
        ]
        let note = TransferResults.skippedSettingsNote(settings)
        for setting in settings {
            #expect(note?.contains(setting) == true)
        }
    }
}
