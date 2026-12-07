//
//  AgentResultPaneView.swift
//  TablePro
//

import SwiftUI

// Reviewable output only, so the floor stays strict without a dialog per statement; working text stays in the chat.
internal struct AgentResultPaneView: View {
    @ObservedObject internal var session: AgentSession
    internal let connection: DatabaseConnection?
    internal let contentMode: ConnectionWorkspaceContentMode

    // One per window: the column outlives every session switch, so entries are named by their session.
    @StateObject private var artifacts = AgentArtifactCache()

    var body: some View {
        let artifact = artifacts.artifact(for: session)
        VStack(spacing: 0) {
            TrailingPaneHeaderView(
                surface: .agentResult,
                contentMode: contentMode,
                paneState: nil
            ) { section in
                menuSection(section)
            }
            content(artifact)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    @ViewBuilder
    private func menuSection(_ section: TrailingPaneMenuSection) -> some View {
        switch section {
        case .resultView:
            segmentPicker
        case .jsonReading, .conversations, .clearRecents:
            EmptyView()
        }
    }

    // The choice is the session's, so switching sessions never hands one the other's view.
    private var segmentPicker: some View {
        Picker(String(localized: "Result view"), selection: $session.resultSegment) {
            ForEach(AgentResultSegment.allCases, id: \.self) { item in
                Label(item.title, systemImage: item.symbolName)
                    .tag(item)
            }
        }
        .pickerStyle(.inline)
        .labelsHidden()
    }

    @ViewBuilder
    private func content(_ artifact: AgentArtifact) -> some View {
        switch session.resultSegment {
        case .sql:
            AgentProposedStatementsView(statements: artifact.statements)
        case .results:
            AgentResultRowsView(runs: artifact.runs, artifacts: artifacts, connection: connection)
        }
    }
}
