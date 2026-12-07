//
//  ResultSuccessView.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

struct ResultSuccessView: View {
    let rowsAffected: Int
    let executionTime: TimeInterval?
    let statusMessage: String?
    var serverOutput: PluginServerOutput = .none

    private var message: String? {
        QueryResultStates.statementRanMessage(rowsAffected: rowsAffected, executionTime: executionTime)
    }

    private var footnote: String? {
        guard let statusMessage, !statusMessage.isEmpty else { return nil }
        return statusMessage
    }

    var body: some View {
        if serverOutput.isEmpty {
            StatePane(.empty(PaneState.Empty(
                title: QueryResultStates.statementRanTitle,
                message: message,
                systemImage: "checkmark.circle",
                footnote: footnote
            )))
        } else {
            VStack(spacing: 0) {
                compactSummary
                Divider()
                ServerOutputView(output: serverOutput)
            }
        }
    }

    // One line, so the server output under it gets the height.
    private var compactSummary: some View {
        HStack {
            Label(QueryResultStates.statementRanTitle, systemImage: "checkmark.circle")
            if let message {
                Text(message)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            if let footnote {
                Text(footnote)
                    .foregroundStyle(.secondary)
            }
            Spacer()
        }
        .font(.subheadline)
        .padding(.horizontal)
        .padding(.vertical, 8)
    }
}

#Preview {
    ResultSuccessView(
        rowsAffected: 5,
        executionTime: 0.042,
        statusMessage: "Processed: 1.5 GB"
    )
    .frame(width: 400, height: 300)
}

#Preview("With output") {
    ResultSuccessView(
        rowsAffected: 0,
        executionTime: 0.012,
        statusMessage: nil,
        serverOutput: PluginServerOutput(lines: ["Hello from PL/SQL"], isTruncated: false)
    )
    .frame(width: 400, height: 300)
}
