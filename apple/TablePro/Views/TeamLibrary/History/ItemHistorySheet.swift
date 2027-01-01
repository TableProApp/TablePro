//
//  ItemHistorySheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// An item's earlier versions on one side, and on the other what the chosen one would change. It stays open after a restore
// and says how it went.
internal struct ItemHistorySheet: View {
    @StateObject private var model: ItemHistoryModel
    @State private var restoring: RestoreQuestion?
    @State private var asksClear = false
    @State private var showsApprovals = false
    @Environment(\.dismiss) private var dismiss

    init(target: ItemHistoryTarget) {
        _model = StateObject(wrappedValue: ItemHistoryModel(target: target))
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Versions of “%@”"), model.name),
            lead: String(
                format: String(localized: """
                    %@ keeps the last 10 versions of each item, for everyone in it. Saved passwords aren't kept, but one typed into a \
                    query, a URL or a startup command is.
                    """),
                model.vaultName
            )
        ) {
            VStack(alignment: .leading) {
                if model.read?.mayBeOld == true {
                    NoticeLabel(ItemHistoryPresentation.mayBeOld)
                        .accessibilityIdentifier("item-history-may-be-old")
                }
                content
                status
            }
        } auxiliary: {
            if model.access?.canClear == true {
                Button(String(localized: "Clear History…"), role: .destructive) { asksClear = true }
                    .secondaryActionStyle()
                    .disabled(!model.canClear)
                    .accessibilityIdentifier("item-history-clear")
            }
        } actions: {
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
                .accessibilityIdentifier("item-history-done")
            if model.access?.canRestore == true {
                Button(String(localized: "Restore…")) { restoring = model.selected.flatMap(model.question) }
                    .secondaryActionStyle()
                    .disabled(model.selected.map { !model.canRestore($0) } ?? true)
                    .accessibilityHint(Text("Asks before it changes anything"))
                    .accessibilityIdentifier("item-history-restore")
            }
        }
        .fittedSheet(minWidth: 680, idealWidth: 780, minHeight: 440, idealHeight: 560)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("item-history-sheet")
        .task { await model.load() }
        .onChange(of: model.isOver) { isOver in
            guard isOver else { return }
            restoring = nil
            asksClear = false
            showsApprovals = false
            model.showsConflicts = false
            dismiss()
        }
        .sheet(item: $restoring) { question in
            RestoreVersionSheet(model: model, question: question)
        }
        .background {
            Color.clear.sheet(isPresented: $showsApprovals, onDismiss: reload) {
                SyncApprovalReviewSheet(model: .shared)
            }
        }
        .background {
            Color.clear.sheet(isPresented: $model.showsConflicts, onDismiss: reload) {
                TeamLibraryFieldConflictSheet(model: TeamLibrary.shared.conflicts)
            }
        }
        .messageAlert(isPresented: $asksClear) { [model] in
            .loss(
                ItemHistoryPresentation.clearQuestion(name: model.name),
                message: ItemHistoryPresentation.clearConsequence(
                    of: model.target.item.kind,
                    isDeleted: model.isDeleted,
                    vault: model.vaultName
                ),
                verb: String(localized: "Clear History")
            ) {
                Task { await model.clear() }
            }
        }
    }

    @ViewBuilder private var content: some View {
        if model.versions.isEmpty {
            placeholder
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            HSplitView {
                list
                    .frame(minWidth: 220, idealWidth: 260, maxWidth: 340, maxHeight: .infinity)
                detail
                    .frame(minWidth: 360, maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    @ViewBuilder private var placeholder: some View {
        if model.history != nil {
            Text("There are no earlier versions yet.")
                .foregroundStyle(.secondary)
                .accessibilityIdentifier("item-history-empty")
        } else if model.problem == nil {
            ProgressView(String(localized: "Loading versions…"))
                .controlSize(.small)
        }
    }

    private var list: some View {
        List(model.versions, id: \.version, selection: $model.selection) { version in
            let state = ItemHistoryPresentation.state(of: version, isCurrent: model.isCurrent(version))
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: ItemHistoryPresentation.date(of: version))
                Text(verbatim: ItemHistoryPresentation.detail(of: version))
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                if let state {
                    Text(verbatim: state)
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
            }
            .padding(.vertical, 2)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("item-history-version-\(version.version)")
        }
        .listStyle(.bordered(alternatesRowBackgrounds: false))
        .accessibilityLabel(Text("Versions"))
    }

    @ViewBuilder private var detail: some View {
        ScrollView {
            if let version = model.selected {
                ItemVersionDetail(model: model, version: version)
                    .padding(.horizontal)
            }
        }
    }

    // How an action ended stays beside a list that didn't load again after it.
    @ViewBuilder private var status: some View {
        if let outcome = model.outcome {
            NoticeLabel(outcome, severity: .info)
                .accessibilityIdentifier("item-history-outcome")
        }
        if let problem = model.problem {
            HStack(alignment: .firstTextBaseline) {
                NoticeLabel(problem.text)
                    .accessibilityIdentifier("item-history-problem")
                Spacer(minLength: 12)
                if let title = problem.step.button {
                    Button(title) { open(problem.step) }
                        .fixedSize()
                } else if model.missedRead, problem.step == .none {
                    Button(String(localized: "Try Again"), action: reload)
                        .fixedSize()
                }
            }
        } else if model.work == .restoring || model.work == .clearing {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Working"))
        }
    }

    private func reload() {
        Task { await model.load() }
    }

    private func open(_ step: ItemHistoryStep) {
        switch step {
        case .review: showsApprovals = true
        case .conflict: model.showsConflicts = true
        case .signIn: WindowOpener.shared.openSettings(SettingsLocation(pane: .account, routes: []))
        case .approveDevice: WindowOpener.shared.openSettings(SettingsLocation(page: .accountEncryption))
        case .none, .accessAgain, .loadAgain: break
        }
    }
}

private struct ItemVersionDetail: View {
    @ObservedObject var model: ItemHistoryModel
    let version: ItemVersionInfo

    var body: some View {
        let rows = model.rows(of: version)
        VStack(alignment: .leading, spacing: 10) {
            if let text = ItemHistoryPresentation.explanation(of: version) {
                Text(verbatim: text)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else if model.isCurrent(version) {
                Text("The vault has it like this now.")
                    .foregroundStyle(.secondary)
            } else if rows.isEmpty {
                Text("This version is the same as the vault's copy on this Mac.")
                    .foregroundStyle(.secondary)
            } else {
                Text(verbatim: ItemHistoryPresentation.heading(showsWhole: model.showsWhole(version)))
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                ItemVersionRows(rows: rows)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// The review's rows. A query both sides have shows line by line.
private struct ItemVersionRows: View {
    let rows: [SyncApprovalItem.Row]

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(rows) { row in
                if let pairs = Self.lines(of: row) {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: row.label)
                            .foregroundStyle(.secondary)
                        TextDiffView(
                            pairs: pairs,
                            beforeLabel: String(localized: "Now"),
                            afterLabel: String(localized: "This Version"),
                            layout: .unified,
                            textStyle: .body
                        )
                    }
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("item-history-field-\(row.id)")
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        Text(verbatim: row.label)
                            .foregroundStyle(.secondary)
                            .multilineTextAlignment(.trailing)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(width: 130, alignment: .trailing)
                        SyncApprovalChange(row: row)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .accessibilityElement(children: .ignore)
                    .accessibilityLabel(Text(SyncApprovalPresentation.spoken(row)))
                    .accessibilityIdentifier("item-history-field-\(row.id)")
                }
            }
        }
    }

    private static func lines(of row: SyncApprovalItem.Row) -> [DiffPair]? {
        guard row.id == "/query", case .code(let now)? = row.from, case .code(let version) = row.to,
              case .lineDiff(let pairs) = FileConflictDiff.comparison(mine: now, disk: version)
        else { return nil }
        return pairs
    }
}

// The one question before a restore. Return answers nothing, since it changes the item for everyone.
private struct RestoreVersionSheet: View {
    let model: ItemHistoryModel
    let question: RestoreQuestion
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        DialogScaffold(
            ItemHistoryPresentation.question(name: model.name),
            lead: ItemHistoryPresentation.consequence(
                vault: model.vaultName, isDeleted: question.read.info.current == nil
            )
        ) {
            VStack(alignment: .leading, spacing: 12) {
                ForEach(question.notes, id: \.self) { note in
                    NoticeLabel(note)
                }
                if !question.rows.isEmpty {
                    Text(verbatim: ItemHistoryPresentation.heading(showsWhole: true))
                        .font(.headline)
                        .accessibilityAddTraits(.isHeader)
                    ScrollView {
                        ItemVersionRows(rows: question.rows)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .frame(minHeight: 120, idealHeight: 260)
                }
            }
        } actions: {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Restore")) {
                dismiss()
                Task { await model.restore(question) }
            }
            .secondaryActionStyle()
            .accessibilityIdentifier("item-history-confirm-restore")
        }
        .fittedSheet(minWidth: 480, idealWidth: 540)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("item-history-restore-sheet")
    }
}
