//
//  ResultComparisonView.swift
//  TablePro
//

import SwiftUI

internal struct ResultComparisonView: View {
    @ObservedObject internal var model: ResultComparisonModel

    @Environment(\.controlActiveState) private var controlActiveState

    internal var body: some View {
        VStack(spacing: 0) {
            sides
            notices
            Divider()
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onChange(of: controlActiveState) { state in
            guard state == .key else { return }
            model.refreshCandidates()
        }
        .onDisappear { model.cancel() }
    }

    // MARK: - Sides

    // The Side column says Left and Right, so the window says which result, tab and connection each one is.
    private var sides: some View {
        HStack(spacing: 16) {
            side(String(localized: "Left"), model.left, identifier: "result-comparison.left")
            if let right = model.right {
                side(String(localized: "Right"), right, identifier: "result-comparison.right")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
    }

    private func side(_ name: String, _ side: ResultComparisonSide, identifier: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(name)
                .fontWeight(.semibold)
            Text(side.title)
                .truncationMode(.middle)
            Text(side.detail)
                .foregroundStyle(.secondary)
                .truncationMode(.middle)
        }
        .font(.callout)
        .lineLimit(1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .help([side.title, side.detail].joined(separator: ", "))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(identifier)
    }

    // MARK: - Notices

    private var notices: some View {
        ForEach(model.notices) { notice in
            NoticeBar(severity: .info, message: notice.message, detail: notice.detail, detailLineLimit: 4)
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        switch model.state {
        case .compared(let answer):
            if answer.comparison.entries.contains(where: { model.filter.matches($0.kind) }) {
                ResultComparisonGrid(
                    comparison: answer.comparison,
                    left: model.left,
                    right: answer.right,
                    pairing: answer.pairing,
                    filter: model.filter
                )
            } else {
                CompareRowsStandIn(reason: .noRowsMatch)
            }
        case .comparing:
            ProgressView(String(localized: "Comparing…"))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .gridStandInBackground()
        case .failed(let message):
            StatePane(.unavailable(PaneState.Unavailable(
                title: String(localized: "Couldn't Compare"),
                message: message,
                systemImage: "exclamationmark.triangle",
                action: PaneAction(String(localized: "Match Whole Rows")) { model.matchWholeRows() }
            )))
            .gridStandInBackground()
        case .idle(let reason):
            idleStandIn(reason)
        }
    }

    private func idleStandIn(_ reason: ResultComparisonIdleReason) -> some View {
        let state = ResultComparisonIdleState(reason, offersOthers: !model.otherCandidates.isEmpty)
        return StatePaneLayout {
            Label(state.title, systemImage: state.systemImage)
        } description: {
            Text(state.message)
        } actions: {
            if !model.otherCandidates.isEmpty {
                compareWithMenu
            }
        }
        .gridStandInBackground()
    }

    private var compareWithMenu: some View {
        Menu(String(localized: "Compare With")) {
            ForEach(ResultComparisonModel.grouped(model.otherCandidates), id: \.group) { group in
                Section(group.group) {
                    ForEach(group.candidates) { candidate in
                        Button(candidate.title) { model.chooseRight(candidate.id) }
                    }
                }
            }
        }
        .fixedSize()
        .heroControlSize()
        .accessibilityIdentifier("result-comparison.choose")
    }
}
