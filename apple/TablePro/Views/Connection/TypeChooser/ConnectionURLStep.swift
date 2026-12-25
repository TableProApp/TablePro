//
//  ConnectionURLStep.swift
//  TablePro
//

import SwiftUI
import TableProConnectionLibrary
import TableProPluginKit

// Import from URL as a page of the New Connection sheet: paste, read what was found, then go on to the filled form.
// The field is never filled from the clipboard on appear: a programmatic read of the general pasteboard asks the user
// first, and a paste the user makes does not.
struct ConnectionURLStep: View {
    let onContinue: (ParsedConnectionURL) -> Void
    let onBack: () -> Void
    let onCancel: () -> Void

    @State private var urlString = ""
    @State private var parseError: String?
    @FocusState private var fieldFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            ConnectionStepHeader(
                title: String(localized: "Import from URL"),
                lead: String(localized: "Paste a connection URL. TablePro reads the database type and fills in the form.")
            ) {
                EmptyView()
            }
            Form {
                Section {
                    TextField(
                        String(localized: "URL"),
                        text: $urlString,
                        prompt: Text(verbatim: "postgresql://user@host:5432/database")
                    )
                    .focused($fieldFocused)
                    .onSubmit(submit)
                    .accessibilityIdentifier("connection-url-field")
                } footer: {
                    FormFooter {
                        if let parseError {
                            NoticeLabel(parseError, severity: .error)
                        }
                    }
                }
                if let parsed = parsedURL {
                    ConnectionURLSummary(parsed: parsed)
                }
            }
            .formStyle(.grouped)
            DialogFooter {
                EmptyView()
            } actions: {
                Button(String(localized: "Cancel"), action: onCancel)
                    .keyboardShortcut(.cancelAction)
                    .secondaryActionStyle()
                    .accessibilityIdentifier("connection-url-cancel")
                Button(String(localized: "Back"), action: onBack)
                    .secondaryActionStyle()
                    .help(String(localized: "Choose the kind of database instead"))
                    .accessibilityIdentifier("connection-url-back")
                Button(String(localized: "Continue"), action: submit)
                    .keyboardShortcut(.defaultAction)
                    .primaryActionStyle()
                    .disabled(trimmedURL.isEmpty)
                    .accessibilityIdentifier("connection-url-continue")
            }
            .controlSize(.large)
            .padding()
        }
        .onAppear { fieldFocused = true }
        .onChange(of: urlString) { _ in parseError = nil }
    }

    private var trimmedURL: String {
        urlString.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var parsedURL: ParsedConnectionURL? {
        guard !trimmedURL.isEmpty, case .success(let parsed) = ConnectionURLParser.parse(trimmedURL) else { return nil }
        return parsed
    }

    private func submit() {
        guard !trimmedURL.isEmpty else { return }
        switch ConnectionURLParser.parse(trimmedURL) {
        case .success(let parsed):
            onContinue(parsed)
        case .failure(let error):
            parseError = error.localizedDescription
        }
    }
}

// What the form will be filled with, in the rows the form names them by.
private struct ConnectionURLSummary: View {
    let parsed: ParsedConnectionURL

    var body: some View {
        Section(String(localized: "Found in the URL")) {
            LabeledContent(String(localized: "Database Type")) {
                Label {
                    Text(verbatim: snapshot?.displayName ?? parsed.type.rawValue)
                } icon: {
                    ConnectionTile(type: parsed.type, identityColor: nil, size: 16)
                }
            }
            switch snapshot?.connectionMode ?? .network {
            case .fileBased:
                row(String(localized: "Path"), parsed.database)
            case .apiOnly:
                row(String(localized: "Host"), parsed.host)
            case .network:
                if let socketPath = parsed.localSocketPath {
                    row(String(localized: "Socket"), socketPath)
                } else if let multiHost = parsed.multiHost, multiHost.contains(",") {
                    row(String(localized: "Hosts"), multiHost)
                } else {
                    row(String(localized: "Host"), parsed.port.map { HostListEndpoint(host: parsed.host, port: $0).entry } ?? parsed.host)
                }
                row(String(localized: "User"), parsed.username)
                row(String(localized: "Database"), parsed.database)
                row(String(localized: "Service"), parsed.oracleServiceName ?? "")
                row("SSH", parsed.sshHost ?? "")
            }
        }
    }

    private var snapshot: PluginMetadataSnapshot? {
        PluginMetadataRegistry.shared.snapshot(for: parsed.type)
    }

    @ViewBuilder
    private func row(_ label: String, _ value: String) -> some View {
        if !value.isEmpty {
            LabeledContent(label) {
                Text(verbatim: value)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .textSelection(.enabled)
            }
        }
    }
}
