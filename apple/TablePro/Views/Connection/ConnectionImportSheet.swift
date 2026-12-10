//
//  ConnectionImportSheet.swift
//  TablePro
//

import SwiftUI
import TableProImport

struct ConnectionImportSheet: View {
    let fileURL: URL
    let onCancel: () -> Void
    let onFinished: (ImportOutcome) -> Void

    @State private var phase: Phase = .loading
    @State private var passphrase = ""
    @State private var passphraseError: String?
    @State private var isDecrypting = false

    private enum Phase {
        case loading
        case passphrase(Data)
        case review(ImportPreview)
        case failed(String)
    }

    private enum FileContents: Sendable {
        case encrypted(Data)
        case bundle(ConnectionBundle)
        case unreadable(String)
    }

    var body: some View {
        Group {
            switch phase {
            case .loading:
                StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the file…"))))
            case .passphrase:
                passphraseView
            case .review(let preview):
                ImportReviewStep(
                    title: String(format: String(localized: "Import from %@"), fileURL.lastPathComponent),
                    banner: nil,
                    preview: preview,
                    onBack: nil,
                    onCancel: onCancel,
                    onFinished: onFinished
                )
            case .failed(let message):
                errorView(message)
            }
        }
        .importSheetFrame()
        .task { await loadFile() }
        .task(id: isDecrypting) {
            guard isDecrypting else { return }
            await decryptFile()
            isDecrypting = false
        }
    }

    private func errorView(_ message: String) -> some View {
        StatePane(.failed(PaneState.Failure(
            title: String(localized: "Couldn't Read the File"),
            message: message,
            primary: PaneAction(String(localized: "Close"), identifier: "import-file-close") { onCancel() }
        )))
    }

    // A secret the file needs, asked on the sheet's own scaffold: the step before its review.
    private var passphraseView: some View {
        DialogScaffold(
            String(localized: "Enter the File’s Password"),
            lead: String(
                format: String(localized: "“%@” is encrypted. Enter the password it was exported with."),
                LoadableExtensionPrompt.singleLine(fileURL.lastPathComponent)
            ),
            primary: DialogAction(
                String(localized: "Decrypt"),
                isEnabled: !passphrase.isEmpty && !isDecrypting,
                identifier: "import-file-decrypt",
                perform: requestDecrypt
            ),
            cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
        ) {
            Form {
                SecureField(String(localized: "Password:"), text: $passphrase)
                    .onSubmit { requestDecrypt() }
                    .accessibilityIdentifier("import-file-password")
                if let passphraseError {
                    NoticeLabel(passphraseError, severity: .error)
                        .font(.callout)
                }
            }
            .formStyle(.columns)
            Spacer(minLength: 0)
        }
    }

    private func requestDecrypt() {
        guard !passphrase.isEmpty, !isDecrypting else { return }
        isDecrypting = true
    }

    private func loadFile() async {
        guard case .loading = phase else { return }
        switch await Self.readFile(at: fileURL) {
        case .encrypted(let data):
            phase = .passphrase(data)
        case .bundle(let bundle):
            await showReview(of: bundle)
        case .unreadable(let message):
            phase = .failed(message)
        }
    }

    private func decryptFile() async {
        guard case .passphrase(let data) = phase else { return }
        do {
            let bundle = try await Self.decrypt(data, passphrase: passphrase)
            passphraseError = nil
            passphrase = ""
            await showReview(of: bundle)
        } catch {
            passphrase = ""
            // Only a failed decryption can be fixed by another passphrase; a file that decrypts but cannot be read cannot.
            guard case .decryptionFailed? = error as? ConnectionBundleError else {
                phase = .failed(error.localizedDescription)
                return
            }
            passphraseError = error.localizedDescription
        }
    }

    private func showReview(of bundle: ConnectionBundle) async {
        let collected = CollectedImport(bundle: bundle, source: .file(name: fileURL.lastPathComponent))
        do {
            let preview = try await ImportReviewLoader.preview(of: collected)
            phase = .review(preview)
        } catch {
            phase = .failed(ImportReviewLoader.message(for: error))
        }
    }

    @concurrent
    nonisolated private static func readFile(at url: URL) async -> FileContents {
        do {
            let data = try Data(contentsOf: url)
            if ConnectionBundleCodec.isEncrypted(data) {
                return .encrypted(data)
            }
            return .bundle(try ConnectionBundleCodec.decode(data))
        } catch {
            return .unreadable(error.localizedDescription)
        }
    }

    @concurrent
    nonisolated private static func decrypt(_ data: Data, passphrase: String) async throws -> ConnectionBundle {
        try await ConnectionBundleCodec.decode(data, passphrase: passphrase)
    }
}
