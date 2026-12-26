import AppKit
import SwiftUI
import TableProImport

internal enum ImportReviewBanner: Equatable {
    case credentialsNotRead
    case warning(String)
    case notice(String)
}

internal struct ImportReviewStep: View {
    let title: String
    let banner: ImportReviewBanner?
    let onBack: (() -> Void)?
    let onCancel: () -> Void
    let onFinished: (ImportOutcome) -> Void

    @StateObject private var review: ImportReview
    @State private var isRequestingImport = false

    init(
        title: String,
        banner: ImportReviewBanner?,
        preview: ImportPreview,
        onBack: (() -> Void)?,
        onCancel: @escaping () -> Void,
        onFinished: @escaping (ImportOutcome) -> Void
    ) {
        self.title = title
        self.banner = banner
        self.onBack = onBack
        self.onCancel = onCancel
        self.onFinished = onFinished
        _review = StateObject(wrappedValue: ImportReview(preview: preview))
    }

    var body: some View {
        DialogScaffold(title, lead: Self.leadLine(for: review.preview, selectedCount: review.selectedConnectionCount)) {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(Self.banners(banner, for: review.preview).enumerated()), id: \.offset) { _, banner in
                    bannerView(banner)
                }
                ImportPreviewList(review: review)
            }
        } auxiliary: {
            if let onBack {
                Button(String(localized: "Back")) { onBack() }
                    .secondaryActionStyle()
                    .disabled(isRequestingImport)
            }
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: String.localizedStringWithFormat(
                    String(localized: "%d of %d connections selected"),
                    review.selectedConnectionCount,
                    review.preview.connections.count
                ))
                if !review.preview.queries.isEmpty {
                    Text(verbatim: String.localizedStringWithFormat(
                        String(localized: "%d of %d saved queries selected"),
                        review.includedQueryCount,
                        review.preview.queries.count
                    ))
                }
            }
            .font(.callout)
            .foregroundStyle(.secondary)
            if review.isImporting {
                ProgressView()
                    .controlSize(.small)
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Import"),
                    isEnabled: !review.plan.isEmpty && !isRequestingImport,
                    identifier: "import-review-import"
                ) { isRequestingImport = true },
                cancel: DialogAction(String(localized: "Cancel"), isEnabled: !isRequestingImport) { onCancel() }
            )
        }
        .task(id: isRequestingImport) {
            guard isRequestingImport else { return }
            await runImport()
            isRequestingImport = false
        }
    }

    // Every duplicate starts unchecked, so a file the library already holds opens with nothing selected; this says why.
    static func leadLine(for preview: ImportPreview, selectedCount: Int) -> String? {
        let connections = preview.connections
        guard !connections.isEmpty, selectedCount == 0,
              connections.allSatisfy({ $0.duplicate != nil }) else { return nil }
        return String.localizedStringWithFormat(
            String(localized: "All %lld connections are already in your library. Select the ones to add again and choose how."),
            connections.count
        )
    }

    @ViewBuilder
    private func bannerView(_ banner: ImportReviewBanner) -> some View {
        switch banner {
        case .credentialsNotRead:
            NoticeLabel(
                String(localized: "Some passwords were not read. You can enter them in the connection editor after import."),
                severity: .warning
            )
            .font(.callout)
        case .warning(let text):
            NoticeLabel(text, severity: .warning)
                .font(.callout)
        case .notice(let text):
            NoticeLabel(text, severity: .info)
                .font(.callout)
        }
    }

    private func runImport() async {
        let commanded = review.rowsWithCommands
        var keepsCommands = false
        if !commanded.isEmpty {
            let choice = await AlertHelper.choose(
                title: String(localized: "Import Commands?"),
                message: String(localized: """
                    These connections run commands every time they connect: a tunnel command on this Mac, \
                    SQL on the server, or both.
                    """),
                detail: Self.commandConfirmation(for: commanded),
                choices: [
                    AlertChoice(String(localized: "Import Without Commands"), isDefault: true),
                    AlertChoice(String(localized: "Import Commands")),
                ],
                window: NSApp.keyWindow
            )
            switch choice {
            case 0:
                keepsCommands = false
            case 1:
                keepsCommands = true
            default:
                return
            }
        }
        let outcome = await review.commit(keepingCommands: keepsCommands)
        onFinished(outcome)
    }

    static func banners(_ banner: ImportReviewBanner?, for preview: ImportPreview) -> [ImportReviewBanner] {
        var banners: [ImportReviewBanner] = []
        if let banner {
            banners.append(banner)
        }
        let rules = preview.environment.rules
        let collected = preview.collected
        if collected.connectionsMissing, case .foreignApp(let name) = collected.source {
            banners.append(.warning(String(
                format: String(localized: "Some %@ connections could not be read, so they are not listed."),
                name
            )))
        }
        if !rules.supportsSavedQueries,
           !collected.bundle.savedQueries.isEmpty || !collected.oversizedQueries.isEmpty {
            banners.append(.notice(String(localized: "Saved queries can't be read right now, so they are not imported.")))
        }
        if !rules.supportsCredentialProfiles, !collected.bundle.credentialProfiles.isEmpty {
            banners.append(.notice(String(
                localized: "Credential profiles can't be read right now, so connections keep their own credentials."
            )))
        }
        return banners
    }

    // Every command whole: "Import Commands" keeps exactly this text, so the answer is given against all of it.
    static func commandConfirmation(for rows: [ConnectionRow]) -> String {
        rows.map { row -> String in
            let settings = row.settings
            var lines = [settings.name]
            if let tunnel = tunnelPreview(of: settings) {
                lines.append(tunnel)
            }
            if row.carriesStartupCommands, let startup = settings.startupCommands {
                lines.append(String(
                    format: String(localized: "Startup SQL: %@"),
                    startup.trimmingCharacters(in: .whitespacesAndNewlines)
                ))
            }
            return lines.joined(separator: "\n")
        }
        .joined(separator: "\n\n")
    }

    // Read from the connection the import writes, so the command forwards where the connect will: a host list's first
    // entry or a driver's server fields, never a Host the driver ignores.
    private static func tunnelPreview(of settings: ExportableConnection) -> String? {
        let connection = DatabaseConnection(
            importing: settings,
            id: UUID(),
            groupId: nil,
            tagIds: [],
            credentialProfileId: nil,
            resolvesSSHProfile: { _ in false }
        )
        guard let config = connection.resolvedTunnelCommandConfig else { return nil }
        let endpoint = connection.tunnelForwardEndpoint
        return TunnelCommandBuilder.previewCommand(for: config, remoteHost: endpoint.host, remotePort: endpoint.port)
    }
}

internal extension View {
    func importSheetFrame() -> some View {
        frame(minWidth: 560, idealWidth: 620, maxWidth: .infinity, minHeight: 480, idealHeight: 560, maxHeight: .infinity)
    }
}
