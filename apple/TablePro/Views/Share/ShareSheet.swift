//
//  ShareSheet.swift
//  TablePro
//

import SwiftUI
import TableProFFI

internal struct ShareSheet: View {
    @StateObject private var model: ShareSheetModel
    @ObservedObject private var featureAccess = FeatureAccess.shared
    @State private var linkToRevoke: ShareLink?
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openURL) private var openURL

    init(model: @autoclosure @escaping () -> ShareSheetModel) {
        _model = StateObject(wrappedValue: model())
    }

    var body: some View {
        DialogScaffold(model.isResult ? String(localized: "Share Result") : String(localized: "Share Query")) {
            content
        } auxiliary: {
            // A longer translation of the usage line stacks the link under it rather than cutting the line short.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) { footerUsage; plansLink }
                VStack(alignment: .leading, spacing: 2) { footerUsage; plansLink }
            }
            .font(.callout)
        } actions: {
            actions
        }
        .fittedSheet(
            minWidth: 520,
            idealWidth: 560,
            minHeight: model.isResult ? 560 : 360,
            idealHeight: model.isResult ? 640 : 440
        )
        .interactiveDismissDisabled(model.isCreating)
        // Done and Close carry Return, so Esc closes these two through the window.
        .onExitCommand {
            switch model.phase {
            case .created, .sharingDisabled: dismiss()
            default: break
            }
        }
        .task { await model.load() }
        .onDisappear { model.close() }
        .messageAlert(Binding(
            get: {
                guard let link = linkToRevoke else { return nil }
                return .command(
                    String(format: String(localized: "Revoke “%@”?"), LiveLinkRow.displayTitle(link)),
                    message: String(localized: "Anyone with the link can no longer open it. This can't be undone."),
                    verb: String(localized: "Revoke"),
                    id: "share-revoke-\(link.id)"
                ) { Task { await model.revoke(link) } }
            },
            set: { if $0 == nil { linkToRevoke = nil } }
        ))
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .signedOut:
            StatePane(.unavailable(PaneState.Unavailable(
                title: String(localized: "Sign In to Share"),
                message: String(localized: "Links are made with your TablePro account."),
                systemImage: "person.crop.circle"
            )))
        case .loading:
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Loading"))
        case .loadFailed(let text):
            UnavailableStateView {
                Label(text, systemImage: "wifi.exclamationmark")
            } actions: {
                Button(String(localized: "Try Again")) {
                    Task { await model.load() }
                }
            }
        case .emailUnverified:
            message(String(localized: "Verify your email address to share links."), systemImage: "envelope.badge")
        case .sharingDisabled:
            message(String(localized: "Sharing is turned off for this account."), systemImage: "nosign")
        case .atCap:
            atCapContent
        case .form:
            formContent
        case .created(let url):
            createdContent(url)
        }
    }

    private func message(_ text: String, systemImage: String) -> some View {
        UnavailableStateView {
            Label(text, systemImage: systemImage)
        }
    }

    @ViewBuilder
    private var targetSection: some View {
        if !model.teams.isEmpty {
            Section {
                Picker(String(localized: "Share as"), selection: $model.target) {
                    Text("Personal").tag(ShareTarget.personal)
                    ForEach(model.teams) { team in
                        TeamChoice(team: team)
                            .tag(ShareTarget.team(team.id))
                            .disabled(!team.allowsPublicLinks)
                    }
                }
                .pickerStyle(.radioGroup)
                .disabled(model.isCreating)
                .accessibilityIdentifier("share-sheet-target")
            }
        }
    }

    private var formContent: some View {
        Form {
            targetSection

            Section {
                TextField(String(localized: "Title"), text: $model.title, prompt: Text("Revenue by status"))
                    .accessibilityIdentifier("share-sheet-title")
                TextField(String(localized: "Note"), text: $model.note, prompt: Text("Optional"), axis: .vertical)
                    .lineLimit(2...4)
                    .accessibilityIdentifier("share-sheet-note")
            }

            Section {
                expiryRow
                if let message = model.expiryMessage {
                    NoticeLabel(message, severity: .error)
                        .accessibilityIdentifier("share-sheet-expiry-message")
                }
                if model.isResult, model.hasSharedSQL {
                    Toggle(String(localized: "Hide SQL"), isOn: $model.hidesSQL)
                        .accessibilityIdentifier("share-sheet-hide-sql")
                    if let suggestion = model.hideSQLSuggestion {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            NoticeLabel(suggestion)
                            Spacer(minLength: 8)
                            Button(String(localized: "Hide SQL")) { model.hidesSQL = true }
                                .accessibilityHint(Text("Turns on Hide SQL for this link."))
                                .accessibilityIdentifier("share-sheet-hide-sql-suggestion")
                        }
                    }
                } else if model.isResult {
                    Text("This table view has no SQL to share, so the link shares its rows only.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                passwordRow
                if let message = model.passwordMessage {
                    NoticeLabel(message, severity: .error)
                        .accessibilityIdentifier("share-sheet-password-message")
                }
                downloadRow
                if let message = model.downloadMessage {
                    NoticeLabel(message, severity: .error)
                        .accessibilityIdentifier("share-sheet-download-message")
                }
            }

            if model.isResult {
                previewSection
                if !model.columns.isEmpty {
                    columnsSection
                }
            }

            if let message = model.sqlTooLongMessage {
                Section {
                    NoticeLabel(message, severity: .error)
                        .accessibilityIdentifier("share-sheet-sql-too-long")
                }
            }

            if !model.secretWarnings.isEmpty || model.columnWarning != nil {
                Section {
                    ForEach(model.secretWarnings, id: \.self) { warning in
                        NoticeLabel(warning)
                    }
                    if let warning = model.columnWarning {
                        NoticeLabel(warning)
                    }
                }
            }

            if let failure = model.failureMessage {
                Section {
                    NoticeLabel(failure, severity: .error)
                        .accessibilityIdentifier("share-sheet-error")
                }
            }
        }
        .formStyle(.grouped)
        .disabled(model.isCreating)
    }

    private var expiryRow: some View {
        LabeledContent {
            Picker(String(localized: "Expires"), selection: $model.expiry) {
                ForEach(ShareExpiry.allCases) { expiry in
                    Text(expiry.displayName)
                        .tag(expiry)
                        .disabled(!model.isAvailable(expiry))
                }
            }
            .labelsHidden()
            .fixedSize()
            .accessibilityIdentifier("share-sheet-expiry")
        } label: {
            Text("Expires")
            if let note = model.expiryPlanNote {
                Text(note)
            }
        }
    }

    private var passwordRow: some View {
        LabeledContent {
            // A password the plan no longer allows stays editable, so it can be cleared.
            // A grouped form draws the field without a border, so the prompt is what shows it is there.
            SecureField(String(localized: "Password"), text: $model.password, prompt: Text("Optional"))
                .labelsHidden()
                .frame(maxWidth: 220)
                .disabled(!(model.limits?.allowsPassword ?? false) && model.password.isEmpty)
                .accessibilityIdentifier("share-sheet-password")
        } label: {
            Text("Password")
            if let note = model.passwordPlanNote {
                Text(note)
            }
        }
    }

    private var downloadRow: some View {
        LabeledContent {
            Toggle(String(localized: "Allow viewers to download"), isOn: $model.allowsDownload)
                .labelsHidden()
                .toggleStyle(.switch)
                .disabled(!(model.limits?.allowsDisablingDownload ?? false) && model.allowsDownload)
                .accessibilityIdentifier("share-sheet-allow-download")
        } label: {
            Text("Allow viewers to download")
            if let note = model.downloadPlanNote {
                Text(note)
            }
        }
    }

    private var previewSection: some View {
        Section {
            if let message = model.resultGoneMessage {
                NoticeLabel(message, severity: .error)
                    .accessibilityIdentifier("share-sheet-result-gone")
            } else if model.isSnapshotTooLarge {
                NoticeLabel(String(localized: "This result is too large to share."), severity: .error)
            } else if model.isEveryColumnRemoved {
                NoticeLabel(String(localized: "Keep or mask at least one column to share."), severity: .error)
                    .accessibilityIdentifier("share-sheet-no-columns")
            } else {
                SharePreviewGrid(columns: model.previewColumns, rows: model.previewRows)
                if let note = model.capNote {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier("share-sheet-cap-note")
                }
                if let note = model.columnCapNote {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .accessibilityIdentifier("share-sheet-column-cap-note")
                }
            }
        } header: {
            Text("Rows that will be shared")
        }
    }

    private var columnsSection: some View {
        Section {
            ForEach(model.columns) { column in
                ShareColumnRow(
                    column: column,
                    action: Binding(get: { column.action }, set: { model.setAction($0, forColumn: column.index) }),
                    style: Binding(get: { column.style }, set: { model.setStyle($0, forColumn: column.index) })
                )
            }
        } header: {
            Text("Columns")
        } footer: {
            FormFooter {
                VStack(alignment: .leading, spacing: 4) {
                    Text(model.columnSummary)
                        .accessibilityIdentifier("share-sheet-column-summary")
                    if model.hasDetections {
                        Text("TablePro masked columns that look sensitive. Check them before sharing.")
                            .accessibilityIdentifier("share-sheet-detection-notice")
                    }
                }
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var atCapContent: some View {
        Form {
            targetSection

            Section {
                if let text = model.atCapMessage {
                    Text(text)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if model.showsProUpsell {
                    Text("Pro allows up to 1,000.")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
            }

            Section {
                if model.isLoadingLinks, model.liveLinks.isEmpty {
                    ProgressView()
                        .controlSize(.small)
                        .frame(maxWidth: .infinity)
                        .accessibilityLabel(Text("Loading"))
                }
                ForEach(model.liveLinks) { link in
                    LiveLinkRow(
                        link: link,
                        isRevoking: model.revokingLinkIDs.contains(link.id),
                        revoke: { linkToRevoke = link }
                    )
                }
                if let failure = model.linksFailure {
                    HStack {
                        NoticeLabel(failure, severity: .error)
                        Spacer(minLength: 8)
                        Button(String(localized: "Try Again")) {
                            Task { await model.loadLiveLinks() }
                        }
                        .disabled(model.isLoadingLinks)
                    }
                }
            }
        }
        .formStyle(.grouped)
    }

    private func createdContent(_ url: URL) -> some View {
        VStack(spacing: 14) {
            Label {
                Text("Link copied")
            } icon: {
                Image(systemName: NoticeSeverity.success.symbolName)
                    .foregroundStyle(NoticeSeverity.success.tint)
            }
            .font(.title3.weight(.semibold))
            .accessibilityAddTraits(.isHeader)

            Text(verbatim: url.absoluteString)
                .font(.body.monospaced())
                .textSelection(.enabled)
                .lineLimit(2)
                .truncationMode(.middle)
                .multilineTextAlignment(.center)
                .accessibilityIdentifier("share-sheet-url")

            if let note = model.createdColumnCapNote {
                Text(note)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .accessibilityIdentifier("share-sheet-created-column-cap-note")
            }

            HStack(spacing: 10) {
                Button(String(localized: "Copy")) { model.copyLink() }
                Button(String(localized: "Open in Browser")) { openURL(url) }
            }
        }
        .padding(.horizontal, 32)
    }

    // MARK: - Buttons

    @ViewBuilder
    private var footerUsage: some View {
        if let footer = model.footer {
            Text(footer)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .accessibilityIdentifier("share-sheet-usage")
        }
    }

    @ViewBuilder
    private var plansLink: some View {
        if let offer = model.purchaseOffer(state: featureAccess.state) {
            LicensePurchaseLink(offer: offer)
                .accessibilityIdentifier("share-sheet-buy-license")
                .fixedSize()
        }
    }

    @ViewBuilder
    private var actions: some View {
        switch model.phase {
        case .signedOut:
            cancelButton
            Button(String(localized: "Sign In…")) { model.signIn() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
                .accessibilityIdentifier("share-sheet-sign-in")
        case .emailUnverified:
            cancelButton
            Button(String(localized: "Open Account")) {
                openURL(AccountServices.shared.portal.accountURL)
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
        case .form:
            if model.isCreating {
                ProgressView()
                    .controlSize(.small)
                    .accessibilityLabel(Text("Creating the link"))
            }
            // A create already sent finishes on the server whether or not the sheet stays.
            cancelButton
                .disabled(model.isCreating)
            Button(String(localized: "Create Link")) {
                Task { await model.create() }
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(!model.canCreate)
            .accessibilityIdentifier("share-sheet-create")
        case .created:
            Button(String(localized: "Done")) { dismiss() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
        case .sharingDisabled:
            Button(String(localized: "Close")) { dismiss() }
                .keyboardShortcut(.defaultAction)
                .primaryActionStyle()
        case .loading, .loadFailed, .atCap:
            cancelButton
        }
    }

    private var cancelButton: some View {
        Button(String(localized: "Cancel"), role: .cancel) { dismiss() }
            .keyboardShortcut(.cancelAction)
            .secondaryActionStyle()
    }
}

private struct TeamChoice: View {
    let team: ShareTeam

    var body: some View {
        if team.allowsPublicLinks {
            Text(verbatim: team.name)
        } else {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: team.name)
                Text("Public links are off for this team.")
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

private struct LiveLinkRow: View {
    let link: ShareLink
    let isRevoking: Bool
    let revoke: () -> Void

    static func displayTitle(_ link: ShareLink) -> String {
        link.title.isEmpty ? String(localized: "Untitled") : link.title
    }

    var body: some View {
        LabeledContent {
            HStack(spacing: 8) {
                if link.isSuspended {
                    Text("Suspended")
                        .foregroundStyle(.secondary)
                }
                Button(String(localized: "Revoke"), action: revoke)
                    .disabled(isRevoking)
                    .accessibilityLabel(Text(String(format: String(localized: "Revoke %@"), Self.displayTitle(link))))
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: Self.displayTitle(link))
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text(detail)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var detail: String {
        let created = link.createdAt.formatted(date: .abbreviated, time: .omitted)
        guard let expires = link.expiresAt else { return created }
        return String(
            format: String(localized: "%1$@, expires %2$@"),
            created,
            expires.formatted(date: .abbreviated, time: .omitted)
        )
    }
}

private struct ShareColumnRow: View {
    let column: ShareColumnChoice
    @Binding var action: ShareColumnChoice.Action
    @Binding var style: MaskingStyle

    var body: some View {
        LabeledContent {
            HStack(spacing: 8) {
                Picker(String(format: String(localized: "Sharing for %@"), column.name), selection: $action) {
                    ForEach(ShareColumnChoice.Action.allCases) { action in
                        Text(action.displayName)
                            .tag(action)
                            .disabled(action == .keep && !column.allowsKeep)
                    }
                }
                .labelsHidden()
                .fixedSize()
                if column.action == .mask {
                    Picker(String(format: String(localized: "Mask style for %@"), column.name), selection: $style) {
                        ForEach(column.allowedStyles) { style in
                            Text(style.displayName).tag(style)
                        }
                    }
                    .labelsHidden()
                    .fixedSize()
                }
            }
        } label: {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: column.name)
                    .lineLimit(1)
                    .truncationMode(.middle)
                if let reason {
                    Text(reason)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                }
            }
        }
    }

    private var reason: String? {
        if column.isUntraced {
            return String(localized: "Masked because TablePro cannot tell which table column this comes from.")
        }
        if column.ruleStyle != nil {
            return String(localized: "Masked by this connection's rules")
        }
        guard let detection = column.detection else { return nil }
        return String(format: String(localized: "Looks like: %@"), detection.displayName)
    }
}

private struct SharePreviewGrid: View {
    let columns: [ShareSnapshot.Column]
    let rows: [[ShareCell]]

    var body: some View {
        ScrollView(.horizontal) {
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 4) {
                GridRow {
                    ForEach(columns.indices, id: \.self) { index in
                        HStack(spacing: 3) {
                            Text(verbatim: columns[index].name)
                                .lineLimit(1)
                            if columns[index].masked != nil {
                                Image(systemName: "eye.slash")
                                    .foregroundStyle(.secondary)
                                    .accessibilityLabel(Text("Masked"))
                            }
                        }
                        .font(.caption.weight(.semibold))
                    }
                }
                Divider()
                ForEach(rows.indices, id: \.self) { rowIndex in
                    GridRow {
                        ForEach(columns.indices, id: \.self) { index in
                            cell(rows[rowIndex].indices.contains(index) ? rows[rowIndex][index] : .null)
                        }
                    }
                }
            }
            .padding(.vertical, 4)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Text("Rows that will be shared"))
        .accessibilityIdentifier("share-sheet-preview")
    }

    @ViewBuilder
    private func cell(_ value: ShareCell) -> some View {
        switch value {
        case .null:
            Text(verbatim: "NULL")
                .font(.caption.monospaced())
                .foregroundStyle(.secondary)
        default:
            Text(verbatim: Self.text(value))
                .font(.caption.monospaced())
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(maxWidth: 200, alignment: .leading)
        }
    }

    private static func text(_ value: ShareCell) -> String {
        let line = ShareCellEncoder.previewText(value).prefix(200)
        return line.replacingOccurrences(of: "\n", with: " ", options: .literal)
    }
}
