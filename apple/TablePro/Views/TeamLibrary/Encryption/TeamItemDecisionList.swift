//
//  TeamItemDecisionList.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// Items the owner's Mac can't vouch for, each shown as the server has it. Nothing is preselected and there is no
// answer for all of them: a dishonest server could add items so that the owner encrypts them for everyone.
internal struct TeamItemDecisionList: View {
    @ObservedObject var model: TeamEncryptionModel
    let items: [TeamItemToDecide]
    let onRemove: (TeamItemToDecide) -> Void

    var body: some View {
        Form {
            Section {
                ForEach(items) { item in
                    row(item)
                }
            } header: {
                Text("Keep or Remove")
            } footer: {
                FormFooter {
                    Text("Keep encrypts what the server has now. Remove deletes it for the whole team. Remove anything you don't recognize.")
                }
            }
        }
        .formStyle(.grouped)
        // A grouped Form answers any proposal with the whole height, so it alone is capped (#2930).
        .frame(minHeight: 200, maxHeight: 360)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("team-encryption-decisions")
    }

    private func row(_ item: TeamItemToDecide) -> some View {
        let title = TeamEncryptionText.title(of: item)
        return VStack(alignment: .leading, spacing: 6) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title)
                Text(verbatim: TeamEncryptionText.kind(of: item))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .combine)

            TeamItemContents(item: item)
                .id(item.digest)

            if item.signsInElsewhere {
                NoticeLabel(TeamEncryptionText.signsInElsewhere)
                    .accessibilityIdentifier("team-encryption-destination-\(item.record.id)")
            }

            if model.changedItems.contains(item.record) {
                NoticeLabel(String(localized: "It changed while you were deciding. Look at it again."))
                    .accessibilityIdentifier("team-encryption-changed-\(item.record.id)")
            }

            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(verbatim: TeamEncryptionText.reason(item.reason))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("team-encryption-reason-\(item.record.id)")
                Spacer(minLength: 12)
                if model.work == .deciding(item.record) {
                    ProgressView()
                        .controlSize(.small)
                        .accessibilityLabel(Text("Working"))
                }
                if item.canKeep {
                    Button(String(localized: "Keep")) { Task { await model.decide(item, keeps: true) } }
                        .fixedSize()
                        .disabled(model.work != nil)
                        .accessibilityLabel(Text(String(format: String(localized: "Keep %@"), title)))
                        .accessibilityIdentifier("team-encryption-keep-\(item.record.id)")
                }
                if item.canTryAgain {
                    Button(String(localized: "Try Again")) { Task { await model.resume() } }
                        .fixedSize()
                        .disabled(model.work != nil)
                        .accessibilityLabel(Text(String(format: String(localized: "Try %@ again"), title)))
                        .accessibilityIdentifier("team-encryption-try-again-\(item.record.id)")
                }
                Button(String(localized: "Remove…"), role: .destructive) { onRemove(item) }
                    .fixedSize()
                    .disabled(model.work != nil)
                    .accessibilityLabel(Text(String(format: String(localized: "Remove %@ for the whole team"), title)))
                    .accessibilityIdentifier("team-encryption-remove-\(item.record.id)")
            }
        }
        .accessibilityElement(children: .contain)
    }
}

// Everything the server's copy sets, since Keep vouches for all of it to the whole team.
private struct TeamItemContents: View {
    let item: TeamItemToDecide
    @State private var showsOthers: Bool

    init(item: TeamItemToDecide) {
        self.item = item
        _showsOthers = State(initialValue: item.opensOthers)
    }

    var body: some View {
        if let query = item.query, !query.isEmpty {
            Text(verbatim: query)
                .font(.callout.monospaced())
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("team-encryption-query-\(item.record.id)")
        }

        if let connection = item.connection {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(TeamEncryptionText.details(of: connection)) { detail in
                    line(detail.label, detail.value, isCode: detail.isCode)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("team-encryption-connection-\(item.record.id)")
        }

        if !item.others.isEmpty {
            DisclosureGroup(isExpanded: $showsOthers) {
                VStack(alignment: .leading, spacing: 2) {
                    // By place: a name with a dot in it can spell another member's path, and each has to show.
                    ForEach(Array(item.others.enumerated()), id: \.offset) { _, member in
                        line(member.path, TeamEncryptionText.value(of: member), isCode: member.value != nil)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            } label: {
                Text(verbatim: TeamEncryptionText.moreSettings(item.others.count))
                    .font(.callout)
            }
            .accessibilityIdentifier("team-encryption-others-\(item.record.id)")
        }
    }

    private func line(_ label: String, _ value: String, isCode: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Text(verbatim: label)
                .foregroundStyle(.secondary)
                .frame(width: 130, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: value)
                .font(isCode ? .callout.monospaced() : .callout)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(.callout)
        .accessibilityElement(children: .combine)
    }
}
