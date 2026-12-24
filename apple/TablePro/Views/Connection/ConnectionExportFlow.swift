//
//  ConnectionExportFlow.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI
import TableProImport
import TableProUIModels
import UniformTypeIdentifiers

// Export Connections is one save panel, with the options in its accessory as Mail's Save As keeps Include Attachments.
// An encrypted export asks for its password after Save, as Keychain Access does.
@MainActor
enum ConnectionExportFlow {
    static func run(_ connections: [DatabaseConnection], in window: NSWindow?) async {
        guard !connections.isEmpty else { return }
        let choices = ConnectionExportChoices(
            counts: await ConnectionBundleExporter().savedQueryCounts(for: connections),
            canEncrypt: FeatureAccess.shared.isAvailable(.encryptedExport)
        )
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.tableproConnectionShare]
        panel.nameFieldStringValue = connections.count == 1 ? connections[0].name : String(localized: "Connections")
        panel.title = String(localized: "Export Connections")
        panel.prompt = String(localized: "Export")
        panel.message = connections.count == 1
            ? String(format: String(localized: "Export “%@”."), connections[0].name)
            : String.localizedStringWithFormat(String(localized: "Export %lld connections."), connections.count)
        let accessory = NSHostingView(rootView: ConnectionExportAccessory(choices: choices))
        accessory.frame.size = accessory.fittingSize
        panel.accessoryView = accessory
        panel.isExtensionHidden = false

        let parent = AlertHelper.resolveWindow(window)
        let response: NSApplication.ModalResponse
        if let parent {
            response = await panel.presentAsSheet(for: parent)
        } else {
            response = await panel.begin()
        }
        guard response == .OK, let url = panel.url else { return }

        var passphrase: String?
        if choices.encrypts {
            guard let entered = await ConnectionExportPasswordSheet.ask(in: parent) else { return }
            passphrase = entered
        }
        do {
            let data = try await ConnectionBundleExporter().fileData(
                for: connections,
                options: choices.options,
                passphrase: passphrase
            )
            try data.write(to: url, options: .atomic)
        } catch {
            AlertHelper.showError(error, title: String(localized: "Couldn't Export Connections"), window: parent)
        }
    }
}

@MainActor
final class ConnectionExportChoices: ObservableObject {
    let counts: SavedQueryCounts?
    let canEncrypt: Bool
    @Published var includeSavedQueries = true
    @Published var includeGlobalSavedQueries = false
    @Published var encrypts = false

    init(counts: SavedQueryCounts?, canEncrypt: Bool) {
        self.counts = counts
        self.canEncrypt = canEncrypt
    }

    var offersSavedQueries: Bool {
        counts.map { $0.connectionScoped + $0.global > 0 } ?? false
    }

    // Before the counts arrive, or when they could not be read, the exporter reads the queries itself and reports a
    // failure, so the default never silently drops them.
    var options: BundleExportOptions {
        let hasSavedQueries = counts.map { $0.connectionScoped + $0.global > 0 } ?? true
        let includesSavedQueries = hasSavedQueries && includeSavedQueries
        return BundleExportOptions(
            includesCredentials: encrypts && canEncrypt,
            includesSavedQueries: includesSavedQueries,
            includesGlobalSavedQueries: includesSavedQueries && includeGlobalSavedQueries
        )
    }
}

struct ConnectionExportAccessory: View {
    @ObservedObject var choices: ConnectionExportChoices

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let counts = choices.counts, choices.offersSavedQueries {
                option(
                    String(localized: "Include Saved Queries"),
                    isOn: $choices.includeSavedQueries,
                    detail: ConnectionExportAccessory.savedQueriesCaption(connectionScoped: counts.connectionScoped),
                    identifier: "export-include-saved-queries"
                )
                if counts.global > 0 {
                    option(
                        String(localized: "Also Include Global Saved Queries"),
                        isOn: $choices.includeGlobalSavedQueries,
                        detail: ConnectionExportAccessory.globalSavedQueriesCaption(counts.global),
                        identifier: "export-include-global-saved-queries"
                    )
                    .disabled(!choices.includeSavedQueries)
                    .padding(.leading, 20)
                }
            }
            option(
                String(localized: "Encrypt with Password"),
                isOn: $choices.encrypts,
                detail: choices.canEncrypt
                    ? String(localized: "Saved passwords go in the file, encrypted with a password you choose after Export.")
                    : String(localized: "Encrypting an export, with its saved passwords, needs TablePro Pro."),
                identifier: "export-encrypt"
            )
            .disabled(!choices.canEncrypt)
        }
        .padding(.horizontal, 20)
        .padding(.vertical, 12)
        .frame(width: 440, alignment: .leading)
    }

    private func option(_ title: String, isOn: Binding<Bool>, detail: String, identifier: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Toggle(title, isOn: isOn)
                .toggleStyle(.checkbox)
                .accessibilityIdentifier(identifier)
            Text(verbatim: detail)
                .font(.callout)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.leading, 20)
        }
    }

    static func savedQueriesCaption(connectionScoped count: Int) -> String {
        let readable = String(localized: "Saved queries are written as readable text unless the file is encrypted.")
        guard count > 0 else { return readable }
        let scoped = count == 1
            ? String(localized: "1 saved query that belongs to these connections, with its folder and keyword.")
            : String.localizedStringWithFormat(String(localized: "%d saved queries that belong to these connections, with their folders and keywords."), count)
        return "\(scoped) \(readable)"
    }

    static func globalSavedQueriesCaption(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 saved query that every connection shows.")
            : String.localizedStringWithFormat(String(localized: "%d saved queries that every connection shows."), count)
    }
}

// The password for an encrypted export, asked after Save as Keychain Access asks it.
struct ConnectionExportPasswordSheet: View {
    let onFinish: (String?) -> Void
    @State private var password = ""
    @State private var verify = ""

    private var state: ConnectionExportPassphraseState {
        ConnectionExportPassphraseState.evaluate(passphrase: password, confirmation: verify)
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Encrypt the Export"),
            lead: String(localized: "Anyone who imports the file needs this password. TablePro can't recover it."),
            primary: DialogAction(
                String(localized: "Export"),
                isEnabled: state.allowsExport,
                identifier: "export-password-export"
            ) { onFinish(password) },
            cancel: DialogAction(String(localized: "Cancel"), identifier: "export-password-cancel") { onFinish(nil) }
        ) {
            Form {
                SecureField(String(localized: "Password:"), text: $password, prompt: Text("At least 8 characters"))
                    .accessibilityIdentifier("export-password")
                SecureField(String(localized: "Verify:"), text: $verify, prompt: Text("Enter it again"))
                    .accessibilityIdentifier("export-password-verify")
                if let message = validationMessage {
                    NoticeLabel(message)
                        .font(.callout)
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 380, idealWidth: 440)
    }

    private var validationMessage: String? {
        switch state {
        case .tooShort: String(localized: "Use at least 8 characters.")
        case .mismatch: String(localized: "The passwords don’t match.")
        case .empty, .incomplete, .ok: nil
        }
    }

    @MainActor
    static func ask(in window: NSWindow?) async -> String? {
        await withCheckedContinuation { continuation in
            ConnectionExportPasswordSession(parent: window) { continuation.resume(returning: $0) }.begin()
        }
    }
}

// One password sheet: it answers once, by its buttons or by its parent window closing, which counts as Cancel.
@MainActor
private final class ConnectionExportPasswordSession {
    private let parent: NSWindow?
    private var answer: ((String?) -> Void)?
    private var sheet: NSWindow?
    private var parentClosing: (any NSObjectProtocol)?

    init(parent: NSWindow?, answer: @escaping (String?) -> Void) {
        self.parent = parent
        self.answer = answer
    }

    func begin() {
        let hosting = NSHostingController(rootView: ConnectionExportPasswordSheet { [self] value in finish(value) })
        hosting.sizingOptions = .preferredContentSize
        let shown = NSWindow(contentViewController: hosting)
        shown.styleMask = [.titled]
        shown.title = String(localized: "Encrypt the Export")
        shown.isReleasedWhenClosed = false
        sheet = shown
        guard let parent else {
            shown.center()
            shown.makeKeyAndOrderFront(nil)
            return
        }
        parentClosing = NotificationCenter.default.addObserver(
            forName: NSWindow.willCloseNotification,
            object: parent,
            queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.finish(nil) }
        }
        parent.beginSheet(shown)
    }

    private func finish(_ value: String?) {
        guard let answer else { return }
        self.answer = nil
        if let parentClosing {
            NotificationCenter.default.removeObserver(parentClosing)
        }
        parentClosing = nil
        if let sheet {
            if let sheetParent = sheet.sheetParent {
                sheetParent.endSheet(sheet)
            } else {
                sheet.orderOut(nil)
            }
        }
        sheet = nil
        answer(value)
    }
}
