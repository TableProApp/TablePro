//
//  ForeignKeyReadFailure.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

// Why a foreign key popover shows no rows of the table it points at, in the server's own words.
struct ForeignKeyReadFailure: Equatable {
    let title: String
    let message: String
    // False where the same read can only answer the same: a key that holds text nobody can read, or lacks a column.
    let canRetry: Bool

    init(table: String, message: String, canRetry: Bool = true) {
        title = String(format: String(localized: "Couldn't Read “%@”"), table)
        self.message = message
        self.canRetry = canRetry
    }

    // A server can answer with the statement and a caret under it, and only the first line says what went wrong.
    init(table: String, error: Error) {
        let message = (error as? any PluginDriverError)?.pluginErrorMessage ?? error.localizedDescription
        self.init(
            table: table,
            message: message
                .split(whereSeparator: \.isNewline)
                .lazy
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .first { !$0.isEmpty } ?? message,
            canRetry: (error as? ForeignKeyRowFetcher.FetchFailure)?.isAboutKey != true
        )
    }
}

struct ForeignKeyReadFailureView: View {
    let failure: ForeignKeyReadFailure
    let onRetry: () -> Void

    var body: some View {
        UnavailableStateView {
            Label(failure.title, systemImage: "exclamationmark.triangle")
        } description: {
            RevealedTextView(failure.message)
                .lineLimit(4)
                .textSelection(.enabled)
                .help(failure.message)
                .accessibilityIdentifier("fk-failure-message")
        } actions: {
            if failure.canRetry {
                Button(String(localized: "Try Again"), action: onRetry)
                    .secondaryActionStyle()
                    .accessibilityIdentifier("fk-failure-retry")
            }
        }
    }
}
