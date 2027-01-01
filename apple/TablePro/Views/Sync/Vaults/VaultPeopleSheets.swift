//
//  VaultPeopleSheets.swift
//  TablePro
//

import SwiftUI
import TableProFFI

// The people a vault is about to get, in New Vault and in Add People.
internal struct VaultPeopleEditor: View {
    @ObservedObject var draft: VaultDraft
    let candidates: [TeamPerson]
    let knowsPeople: Bool
    let teamName: String
    let isDisabled: Bool
    let readPeople: @MainActor () async -> Void

    var body: some View {
        let choices = draft.choices(from: candidates)
        VStack(alignment: .leading, spacing: 8) {
            if !draft.entries.isEmpty {
                ScrollView {
                    VStack(spacing: 8) {
                        ForEach(draft.entries) { entry in
                            VStack(alignment: .leading, spacing: 4) {
                                row(entry)
                                if let refusal = entry.refusal {
                                    NoticeLabel(refusal, severity: .error)
                                        .font(.subheadline)
                                }
                            }
                        }
                    }
                    .padding(.trailing, 4)
                }
                .frame(maxHeight: 180)
                // Room for a focus ring, outside the column the rows line up with.
                .padding(.trailing, -4)
            }

            Menu(String(localized: "Add Person")) {
                Button(String(format: String(localized: "Everyone in “%@”"), teamName)) { draft.add(choices) }
                Divider()
                ForEach(choices, id: \.person.account) { choice in
                    Button(VaultText.name(choice.person)) { draft.add([choice]) }
                }
            }
            .fixedSize()
            .disabled(isDisabled || choices.isEmpty)
            .accessibilityIdentifier("vault-people-add")

            if !knowsPeople {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    NoticeLabel(String(localized: """
                        TablePro couldn't read who is in the team, so someone may be missing here. An older server tells that only to the \
                        team's owner and admins.
                        """))
                        .accessibilityIdentifier("vault-people-unread")
                    Button(String(localized: "Try Again")) { Task { await readPeople() } }
                        .fixedSize()
                        .disabled(isDisabled)
                }
            } else if draft.entries.isEmpty, choices.isEmpty {
                Text("There's nobody else with a seat in the team to add.")
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ entry: VaultDraft.Entry) -> some View {
        let name = VaultText.name(entry.person)
        return VaultPersonRow(title: name, status: nil) {
            if draft.usesTeamRoles {
                Text(verbatim: VaultText.roleName(entry.role))
                    .foregroundStyle(.secondary)
            } else {
                Picker(selection: role(of: entry)) {
                    ForEach(VaultDraft.roles, id: \.self) { role in
                        Text(verbatim: VaultText.roleName(role)).tag(role)
                    }
                } label: {
                    Text(verbatim: String(format: String(localized: "Permission for %@"), name))
                }
                .labelsHidden()
                .fixedSize()
            }
            Button(String(localized: "Remove")) { draft.remove(entry.id) }
                .fixedSize()
                .accessibilityLabel(Text(String(format: String(localized: "Remove %@"), name)))
        }
        .disabled(isDisabled)
    }

    private func role(of entry: VaultDraft.Entry) -> Binding<TeamRoleTag> {
        Binding(
            get: { entry.role },
            set: { role in
                guard let index = draft.entries.firstIndex(where: { $0.id == entry.id }) else { return }
                draft.entries[index].role = role
            }
        )
    }
}

internal struct AddVaultPeopleSheet: View {
    @ObservedObject var model: VaultPageModel
    let vault: VaultInfo

    @Environment(\.dismiss) private var dismiss
    @StateObject private var draft: VaultDraft

    init(model: VaultPageModel, vault: VaultInfo) {
        self.model = model
        self.vault = vault
        _draft = StateObject(wrappedValue: VaultDraft(usesTeamRoles: vault.isFirst))
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Add People to “%@”"), model.title),
            lead: String(localized: "They get what is in the vault now and what comes later. Someone new to the team is invited on the web first.")
        ) {
            VStack(alignment: .leading, spacing: 12) {
                VaultPeopleEditor(
                    draft: draft,
                    candidates: model.candidates,
                    knowsPeople: model.knowsPeople,
                    teamName: model.team.name,
                    isDisabled: model.work != nil
                ) {
                    await model.load()
                }
                Text(verbatim: vault.isFirst ? VaultText.permissionsNote + " " + VaultText.firstVaultNote : VaultText.permissionsNote)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } auxiliary: {
            VaultWorkIndicator(isWorking: model.work != nil)
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Add"),
                    isEnabled: !draft.entries.isEmpty && model.work == nil,
                    identifier: "vault-add-people-confirm"
                ) {
                    Task {
                        if await model.add(draft) { dismiss() }
                    }
                },
                cancel: DialogAction(
                    String(localized: "Cancel"),
                    isEnabled: model.work == nil,
                    identifier: "vault-add-people-cancel"
                ) { dismiss() }
            )
        }
        .resizingSheet(width: 480)
    }
}

internal struct VaultWorkIndicator: View {
    let isWorking: Bool

    var body: some View {
        if isWorking {
            ProgressView()
                .controlSize(.small)
                .accessibilityLabel(Text("Working"))
        }
    }
}

internal struct NewVaultSheet: View {
    @StateObject private var model: NewVaultModel
    private let open: (_ vault: String, _ name: String, _ team: VaultTeam) -> Void

    @Environment(\.dismiss) private var dismiss
    @FocusState private var isNameFocused: Bool

    init(model: @autoclosure @escaping () -> NewVaultModel, open: @escaping (String, String, VaultTeam) -> Void) {
        _model = StateObject(wrappedValue: model())
        self.open = open
    }

    var body: some View {
        NewVaultForm(model: model, draft: model.draft, isNameFocused: $isNameFocused) {
            finish()
        } cancel: {
            // The vault is on the server by then, so its page opens with whoever got in.
            if model.madeVault != nil {
                finish()
                return
            }
            dismiss()
            if model.mayExist { Task { await model.readPeople() } }
        }
        .onAppear { isNameFocused = true }
    }

    private func finish() {
        dismiss()
        if let made = model.madeVault, let team = model.team {
            open(made.id, made.name, team)
        }
    }
}

private struct NewVaultForm: View {
    @ObservedObject var model: NewVaultModel
    @ObservedObject var draft: VaultDraft
    var isNameFocused: FocusState<Bool>.Binding
    let finish: @MainActor () -> Void
    let cancel: @MainActor () -> Void

    private var isMade: Bool { model.madeVault != nil }

    var body: some View {
        DialogScaffold(
            String(localized: "New Vault"),
            lead: isMade ? nil : String(localized: "A vault shares connections, queries and saved passwords with the people you choose.")
        ) {
            VStack(alignment: .leading, spacing: 12) {
                Form {
                    TextField(String(localized: "Name"), text: $model.name, prompt: Text("Production"))
                        .focused(isNameFocused)
                        .disabled(!model.canChange || model.isWorking)
                        .accessibilityIdentifier("new-vault-name")
                    if model.teams.count > 1 {
                        Picker(String(localized: "Team"), selection: $model.teamID) {
                            ForEach(model.teams) { team in
                                Text(verbatim: team.name).tag(team.id)
                            }
                        }
                        .disabled(!model.canChange || model.isWorking)
                        .accessibilityIdentifier("new-vault-team")
                    }
                    LabeledContent(String(localized: "People")) {
                        VStack(alignment: .leading, spacing: 8) {
                            if let owner = model.owner, !owner.isSelf {
                                VaultPersonRow(title: VaultText.name(owner), status: nil) {
                                    Text(verbatim: VaultText.roleName(.owner))
                                        .foregroundStyle(.secondary)
                                }
                            }
                            VaultPeopleEditor(
                                draft: draft,
                                candidates: model.candidates,
                                knowsPeople: model.knowsPeople,
                                teamName: model.team?.name ?? "",
                                isDisabled: model.isWorking
                            ) {
                                await model.readPeople()
                            }
                        }
                        .padding(.top, 4)
                    }
                }
                .formStyle(.columns)

                if !isMade {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: VaultText.nameNote)
                        Text(verbatim: VaultText.permissionsNote)
                        if let owner = model.knownOwner {
                            Text(verbatim: VaultText.onlyHolderNote(owner: owner))
                        }
                    }
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)

                    if model.missesOwner {
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            NoticeLabel(VaultText.unknownOwnerNote)
                                .accessibilityIdentifier("new-vault-owner-unknown")
                            // Until the list is read, the people above have this button.
                            if model.knowsPeople {
                                Button(String(localized: "Try Again")) { Task { await model.readPeople() } }
                                    .fixedSize()
                                    .disabled(model.isWorking)
                            }
                        }
                    }
                }

                if model.isNameTooLong {
                    NoticeLabel(String(localized: "A name has 1 to 100 characters."))
                }
                if let failure = model.failure {
                    NoticeLabel(failure, severity: .error)
                        .accessibilityIdentifier("new-vault-error")
                }
            }
        } auxiliary: {
            VaultWorkIndicator(isWorking: model.isWorking)
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    isMade || model.mayExist ? String(localized: "Try Again") : String(localized: "Create Vault"),
                    isEnabled: model.canCreate,
                    identifier: "new-vault-create"
                ) {
                    Task {
                        if await model.create() { finish() }
                    }
                },
                cancel: DialogAction(
                    isMade ? String(localized: "Open Vault") : String(localized: "Cancel"),
                    isEnabled: !model.isWorking,
                    identifier: "new-vault-cancel",
                    perform: cancel
                )
            )
        }
        .resizingSheet(width: 520)
    }
}

// Deleting can't be undone, so the Owner types the vault's name, which only the app checks (core ADR 0160).
internal struct DeleteVaultSheet: View {
    @ObservedObject var model: VaultPageModel
    let vault: VaultInfo

    @Environment(\.dismiss) private var dismiss
    @State private var typed = ""
    @FocusState private var isNameFocused: Bool

    // Its creator can delete it only while it is unused, and the Owner at any time.
    private var isUsed: Bool { vault.role == .owner }

    private var isConfirmed: Bool {
        !isUsed || typed.trimmingCharacters(in: .whitespacesAndNewlines) == model.title.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    var body: some View {
        let question = VaultText.deletion(vault: model.title, isUsed: isUsed, unsent: model.unsentCount)
        DialogScaffold(
            question.title,
            lead: question.message,
            severity: .warning
        ) {
            if isUsed {
                VStack(alignment: .leading, spacing: 6) {
                    Text(verbatim: String(format: String(localized: "To delete it, type “%@”."), model.title))
                    TextField(String(localized: "Vault name"), text: $typed)
                        .labelsHidden()
                        .focused($isNameFocused)
                        .accessibilityLabel(Text("Vault name"))
                        .accessibilityIdentifier("vault-delete-name")
                }
            }
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Delete Vault"),
                    isDestructive: true,
                    isEnabled: isConfirmed && model.work == nil,
                    identifier: "vault-delete-confirm"
                ) {
                    dismiss()
                    Task { await model.delete() }
                },
                cancel: DialogAction(String(localized: "Cancel"), identifier: "vault-delete-cancel") { dismiss() }
            )
        }
        .resizingSheet(width: 460)
        .onAppear { isNameFocused = isUsed }
    }
}
