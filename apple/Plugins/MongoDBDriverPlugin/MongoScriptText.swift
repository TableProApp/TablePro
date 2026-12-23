import Foundation

/// The messages the script runtime shows a user.
///
/// Gathered here rather than spelled at each throw site because the same wording has to reach the
/// result pane, the diagnostics gutter and the log, and because a message built by interpolating
/// into `String(localized:)` produces a key that never matches the catalog.
nonisolated enum MongoScriptText {
    static func invalidDocument(_ text: String) -> String {
        String(format: String(localized: "This is not a document MongoDB can read: %@"), text)
    }

    static func invalidFilter(_ text: String) -> String {
        String(format: String(localized: "This filter is not a document MongoDB can read: %@"), text)
    }

    static func invalidPipeline(_ text: String) -> String {
        String(format: String(localized: "This pipeline is not something MongoDB can read: %@"), text)
    }

    static var cursorFailed: String {
        String(localized: "MongoDB did not return a cursor for this query.")
    }

    static func unsupportedCursorOption(_ key: String) -> String {
        String(format: String(localized: "A cursor has no .%@() modifier."), key)
    }

    static func wholeNumberExpected(_ key: String) -> String {
        String(format: String(localized: ".%@() takes a whole number."), key)
    }

    static func unsupportedBulkOperation(_ text: String) -> String {
        String(format: String(localized: "bulkWrite does not know this operation: %@"), text)
    }

    static var cancelled: String {
        String(localized: "The script was cancelled.")
    }

    static func unknownOperation(_ name: String) -> String {
        String(format: String(localized: "Unsupported script operation: %@"), name)
    }

    static var unknownCursor: String {
        String(localized: "This cursor has already been closed.")
    }

    static func refusedUnderRead(_ operation: String) -> String {
        String(format: String(localized: "Refused %@: this statement ran as a read."), operation)
    }

    static func refusedDestructive(_ operation: String) -> String {
        String(format: String(localized: "Refused %@: this statement was not approved to drop or delete data."), operation)
    }

    static func refusedServerCode(_ operation: String) -> String {
        String(
            format: String(localized: "Refused %@: this statement was not approved to run server-side code, $out or $merge."),
            operation
        )
    }

    static var refusedWritingPipelineUnderRead: String {
        String(localized: "Refused a pipeline with $out or $merge: this statement ran as a read.")
    }

    static var refusedWritingPipelineInExport: String {
        String(localized: "Refused a pipeline with $out or $merge: an export only reads.")
    }

    static func updateNeedsOperators(_ method: String) -> String {
        String(
            format: String(localized: "%@ needs an update operator such as $set. To replace the whole document, use a replace method."),
            method
        )
    }

    static func replacementTakesNoOperators(_ method: String) -> String {
        String(format: String(localized: "%@ takes a whole document, not update operators such as $set."), method)
    }

    static func missingArgument(_ name: String) -> String {
        String(format: String(localized: "Missing required argument: %@"), name)
    }

    static func cursorAlreadyStarted(_ key: String) -> String {
        String(format: String(localized: ".%@() cannot be set once the cursor has started."), key)
    }

    static var scriptEngineUnavailable: String {
        String(localized: "The MongoDB script engine could not start.")
    }

    static func timedOut(_ seconds: TimeInterval) -> String {
        String(
            format: String(localized: "The script did not finish within %d seconds and was abandoned."),
            Int(seconds.rounded())
        )
    }

    static func printedLines(_ count: Int) -> String {
        String(format: String(localized: "%d line(s) printed"), count)
    }

    /// Printed lines can hold commas of their own, so a comma would not tell one line from the next.
    static func printedSummary(_ lines: [String]) -> String {
        let joined = lines.joined(separator: "; ")
        guard joined.count > 400 else { return joined }
        return String(joined.prefix(400)) + "…"
    }

    static var outputColumn: String {
        String(localized: "output")
    }

    static var resultColumn: String {
        String(localized: "result")
    }

    static func switchedDatabase(_ name: String) -> String {
        String(format: String(localized: "Switched to %@"), name)
    }

    static func writeRefused(code: UInt32) -> String {
        String(format: String(localized: "MongoDB refused the write (error %u)."), code)
    }

    static var insertStoppedAtOversizedDocument: String {
        String(localized: "The insert stopped at a document larger than MongoDB accepts.")
    }

    static func writeNotAcknowledged(reason: String) -> String {
        String(
            format: String(localized: "The write was applied, but the servers did not confirm it as the write concern asks: %@"),
            reason
        )
    }

    static func writesChanged(_ count: Int) -> String {
        String(
            format: String(
                localized: """
                %d document(s) had already been changed when this failed. \
                MongoDB does not undo them, so check the data before you run it again.
                """
            ),
            count
        )
    }

    static var writesMayHaveChanged: String {
        String(
            localized: """
            Some documents may already have been changed when this failed. \
            MongoDB does not undo them, so check the data before you run it again.
            """
        )
    }

    static func writesChangedAndMaybeMore(_ count: Int) -> String {
        String(
            format: String(
                localized: """
                %d document(s), and possibly more that MongoDB does not report, had already been changed \
                when this failed. MongoDB does not undo them, so check the data before you run it again.
                """
            ),
            count
        )
    }
}
