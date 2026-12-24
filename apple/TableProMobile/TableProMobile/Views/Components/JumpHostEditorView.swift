import SwiftUI
import UniformTypeIdentifiers

struct JumpHostEditorView: View {
    let viewModel: ConnectionFormViewModel
    let hopId: UUID

    @State private var keyInputMode: ConnectionFormViewModel.KeyInputMode
    @State private var showKeyImporter = false

    init(viewModel: ConnectionFormViewModel, hopId: UUID) {
        self.viewModel = viewModel
        self.hopId = hopId
        let hasKey = viewModel.jumpHost(hopId)?.keyContent.isEmpty == false
        _keyInputMode = State(initialValue: hasKey ? .paste : .file)
    }

    private var hop: JumpHostDraft? {
        viewModel.jumpHost(hopId)
    }

    private var draft: Binding<JumpHostDraft> {
        Binding(
            get: { viewModel.jumpHost(hopId) ?? JumpHostDraft(id: hopId) },
            set: { value in viewModel.updateJumpHost(hopId) { $0 = value } }
        )
    }

    private var title: String {
        guard let hop, hop.hasHost else { return String(localized: "New Jump Host") }
        return hop.host
    }

    var body: some View {
        Form {
            if viewModel.hostFieldsAreReadOnly(forHop: hopId) {
                Section {
                    LabeledContent("Host", value: hop?.host ?? "")
                    LabeledContent("Port", value: hop.map { $0.port.isEmpty ? "22" : $0.port } ?? "")
                    LabeledContent("Username", value: hop?.username ?? "")
                } footer: {
                    if viewModel.isRouteOnlyHop(hopId) {
                        Text("This hop comes from the Mac's ~/.ssh/config. Change it there.")
                    } else {
                        Text("This hop comes from an SSH profile on your Mac. Change it there.")
                    }
                }
            } else {
                Section {
                    LabeledFormField(
                        "Host",
                        text: draft.host,
                        prompt: Text(verbatim: "bastion.example.com"),
                        input: .identifier(.URL)
                    )
                    LabeledFormField("Port", text: draft.port, prompt: Text(verbatim: "22"), input: .number)
                    LabeledFormField(
                        "Username",
                        text: draft.username,
                        prompt: Text("Required"),
                        input: .identifier(.asciiCapable)
                    )
                }
            }

            keySection
        }
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .fileImporter(isPresented: $showKeyImporter, allowedContentTypes: [.data], allowsMultipleSelection: false) { result in
            if viewModel.importJumpHostKey(result, for: hopId) {
                keyInputMode = .paste
            }
        }
    }

    @ViewBuilder
    private var keySection: some View {
        let usesServerKey = hop?.usesServerKey ?? false
        Section {
            Toggle("Same Key as SSH Server", isOn: draft.usesServerKey)
                .disabled(!viewModel.serverSignsInWithKey && !usesServerKey)

            if !usesServerKey {
                Picker("Input Method", selection: $keyInputMode) {
                    ForEach(ConnectionFormViewModel.KeyInputMode.allCases, id: \.self) { mode in
                        Text(mode.displayName).tag(mode)
                    }
                }
                .pickerStyle(.segmented)

                if keyInputMode == .file {
                    Button {
                        showKeyImporter = true
                    } label: {
                        HStack {
                            Text("Select Private Key…")
                            Spacer()
                            Image(systemName: "folder")
                        }
                    }
                } else {
                    keyEditor
                }

                LabeledFormField("Passphrase", text: draft.keyPassphrase, prompt: Text("Optional"), input: .secret)
            }
        } header: {
            Text("Private Key")
        } footer: {
            if viewModel.jumpHostCredentialsUnreadable {
                FormSectionFooter(failure: ConnectionFormViewModel.jumpHostKeysUnreadableMessage)
            } else {
                FormSectionFooter(
                    // A failed file pick says nothing about a key pasted after it.
                    failure: usesServerKey || keyInputMode == .paste ? nil : viewModel.jumpHostKeyFileErrors[hopId],
                    note: viewModel.serverSignsInWithKey
                        ? nil
                        : Text("The SSH server does not sign in with a private key, so this jump host needs its own key.")
                )
            }
        }
        .disabled(viewModel.jumpHostCredentialsUnreadable)
    }

    private var keyEditor: some View {
        TextEditor(text: draft.keyContent)
            .font(.system(.caption, design: .monospaced))
            .frame(minHeight: 120)
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .overlay(alignment: .topLeading) {
                if hop?.keyContent.isEmpty ?? true {
                    Text("Paste private key (PEM format)")
                        .font(.system(.caption, design: .monospaced))
                        .foregroundStyle(.tertiary)
                        .padding(.top, 8)
                        .padding(.leading, 4)
                        .allowsHitTesting(false)
                }
            }
    }
}
