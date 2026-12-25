import SwiftUI
import TableProPluginKit

// MARK: - Create

// Up to four fields, so labels with colons in columns (design.md, Field style); every field takes the same bezel so
// the values share one leading edge.
struct CreatePrincipalSheet: View {
    @ObservedObject var viewModel: UsersRolesViewModel
    @Environment(\.dismiss) private var dismiss

    @State private var draft: PrincipalCreateDraft

    init(viewModel: UsersRolesViewModel, startsAsRole: Bool = false) {
        self.viewModel = viewModel
        _draft = State(initialValue: PrincipalCreateDraft(isRole: startsAsRole))
    }

    private var definition: PluginPrincipalDefinition {
        draft.definition(for: viewModel.capabilities)
    }

    private var isTaken: Bool {
        !definition.ref.name.isEmpty && viewModel.changeManager.isListedOrStaged(definition.ref)
    }

    private var isValid: Bool {
        draft.isComplete(for: viewModel.capabilities) && !isTaken
    }

    var body: some View {
        DialogScaffold(
            draft.isRole ? String(localized: "New Role") : String(localized: "New User"),
            primary: DialogAction(
                draft.isRole ? String(localized: "Create Role") : String(localized: "Create User"),
                isEnabled: isValid,
                identifier: "usersroles-create"
            ) {
                viewModel.createPrincipal(definition)
                dismiss()
            },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                if !viewModel.capabilities.issuedSecretIsShown {
                    NoticeLabel(
                        String(localized: "Update this plugin in Settings > Plugins first. This version can't show you the new key."),
                        severity: .error
                    )
                }

                if viewModel.capabilities.roleMembership {
                    Picker(String(localized: "Kind:"), selection: $draft.isRole) {
                        Text("User").tag(false)
                        Text("Role").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .fixedSize()
                }

                TextField(String(localized: "Name:"), text: $draft.name, prompt: Text(String(localized: "Required")))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("usersroles-create-name")

                if !viewModel.capabilities.hostScoping, isTaken {
                    takenNotice(String(localized: "A user or role with this name already exists."))
                }

                if viewModel.capabilities.hostScoping {
                    TextField(String(localized: "Host:"), text: $draft.host, prompt: Text(verbatim: "%"))
                        .textFieldStyle(.roundedBorder)
                    LabeledContent("") {
                        Text("Use % to allow any host.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }

                    if isTaken {
                        takenNotice(String(localized: "A user with this name and host already exists."))
                    }
                }

                if draft.takesPassword(for: viewModel.capabilities) {
                    LabeledContent(String(localized: "Password:")) {
                        NewPasswordField(password: $draft.password, prompt: String(localized: "Required"))
                    }
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
        .accessibilityIdentifier("usersroles-create-sheet")
    }

    private func takenNotice(_ message: String) -> some View {
        LabeledContent("") {
            NoticeLabel(message, severity: .error)
                .font(.callout)
        }
        .accessibilityIdentifier("usersroles-create-taken")
    }
}

// MARK: - Change password

struct ChangePasswordSheet: View {
    @ObservedObject var viewModel: UsersRolesViewModel
    let principal: PluginPrincipalRef

    @Environment(\.dismiss) private var dismiss

    @State private var password = ""
    @State private var verify = ""

    private var mismatch: Bool {
        !verify.isEmpty && password != verify
    }

    private var isValid: Bool {
        !password.isEmpty && password == verify
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Change Password"),
            lead: principal.displayName,
            primary: DialogAction(
                String(localized: "Set Password"),
                isEnabled: isValid,
                identifier: "usersroles-set-password"
            ) {
                viewModel.setPassword(password, for: principal)
                dismiss()
            },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                LabeledContent(String(localized: "New password:")) {
                    NewPasswordField(password: $password, prompt: String(localized: "Required"))
                }
                SecureField(String(localized: "Verify:"), text: $verify, prompt: Text(String(localized: "Required")))
                    .textFieldStyle(.roundedBorder)

                if mismatch {
                    LabeledContent("") {
                        NoticeLabel(String(localized: "The passwords do not match."), severity: .error)
                            .font(.callout)
                    }
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
    }
}

// MARK: - Drop

// The person chose Drop Role, so the verb keeps Return (D-16 after native audit Q2); the drop waits for Save Changes.
struct DropPrincipalSheet: View {
    enum OwnedObjects: Hashable {
        case reassign
        case drop
    }

    @ObservedObject var viewModel: UsersRolesViewModel
    let prompt: PrincipalDropPrompt

    @State private var ownedObjects: OwnedObjects = .reassign
    @State private var target: PluginPrincipalRef?

    private var disposition: PrincipalDropPrompt.Disposition? {
        switch ownedObjects {
        case .drop: return .dropOwned
        case .reassign: return target.map { .reassign(to: $0) }
        }
    }

    var body: some View {
        DialogScaffold(
            prompt.title,
            lead: String(localized: "Choose what happens to the objects it owns."),
            primary: DialogAction(
                String(localized: "Drop Role"),
                isEnabled: disposition != nil,
                identifier: "usersroles-drop"
            ) {
                guard let disposition else { return }
                viewModel.confirmDrop(prompt, disposition: disposition)
            },
            cancel: DialogAction(String(localized: "Cancel")) { viewModel.activeSheet = nil }
        ) {
            VStack(alignment: .leading, spacing: 12) {
                ChoiceTiles(
                    label: String(localized: "Owned Objects"),
                    tiles: Self.tiles,
                    selection: $ownedObjects
                )
                if ownedObjects == .reassign {
                    Form {
                        Picker(String(localized: "Reassign to:"), selection: $target) {
                            ForEach(prompt.reassignCandidates, id: \.self) { candidate in
                                Text(candidate.displayName).tag(Optional(candidate))
                            }
                        }
                        .fixedSize()
                    }
                    .formStyle(.columns)
                }
            }
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
        .onAppear {
            target = viewModel.connectedPrincipal ?? prompt.reassignCandidates.first
        }
    }

    static let tiles: [ChoiceTile<OwnedObjects>] = [
        ChoiceTile(
            value: .reassign,
            symbol: "person.crop.circle.badge.checkmark",
            title: String(localized: "Reassign Owned Objects"),
            detail: String(localized: "Another role takes over its tables, views and functions."),
            identifier: "usersroles-drop-reassign"
        ),
        ChoiceTile(
            value: .drop,
            symbol: "trash",
            title: String(localized: "Drop Owned Objects"),
            detail: String(localized: "Its tables, views and functions are dropped with it."),
            identifier: "usersroles-drop-owned"
        ),
    ]
}

// MARK: - Role membership

struct RoleMembershipSheet: View {
    private struct Role: Identifiable {
        let name: String

        var id: String { name }
    }

    @ObservedObject var viewModel: UsersRolesViewModel
    let principal: PluginPrincipalRef

    @Environment(\.dismiss) private var dismiss

    @State private var filter = ""
    @State private var selected: Set<String> = []

    private var roles: [Role] {
        viewModel.changeManager.principals
            .filter { $0.isRole && $0.ref != principal }
            .map { Role(name: $0.ref.name) }
    }

    private var shownRoles: [Role] {
        let query = filter.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else { return roles }
        return roles.filter { $0.name.localizedCaseInsensitiveContains(query) }
    }

    private var hasRoles: Bool { !roles.isEmpty }

    private var allShownChecked: Bool? {
        let checked = checkedCount(in: shownRoles)
        if checked == 0 { return false }
        return checked == shownRoles.count ? true : nil
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Member Of"),
            lead: principal.displayName,
            primary: DialogAction(String(localized: "Done"), isEnabled: hasRoles, identifier: "usersroles-membership-done") {
                apply()
                dismiss()
            },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            if hasRoles {
                CheckableObjectList(
                    searchText: $filter,
                    searchPrompt: String(localized: "Filter Roles"),
                    listLabel: String(localized: "Member Of"),
                    items: shownRoles,
                    isChecked: { selected.contains($0.name) },
                    setChecked: { role, isOn in
                        if isOn {
                            selected.insert(role.name)
                        } else {
                            selected.remove(role.name)
                        }
                    },
                    allChecked: allShownChecked,
                    toggleAll: {
                        if allShownChecked == true {
                            selected.subtract(shownRoles.map(\.name))
                        } else {
                            selected.formUnion(shownRoles.map(\.name))
                        }
                    },
                    summary: String(
                        format: String(localized: "%1$lld of %2$lld roles"),
                        Int64(checkedCount(in: roles)),
                        Int64(roles.count)
                    ),
                    visibleRows: 6,
                    identifierPrefix: "usersroles-membership"
                ) { role in
                    Text(verbatim: role.name)
                }
            } else {
                StatePane(.empty(PaneState.Empty(
                    title: String(localized: "No Roles"),
                    message: String(localized: "Create a role first, then make this one a member of it."),
                    systemImage: "person.2",
                    primary: PaneAction(String(localized: "New Role…"), identifier: "usersroles-membership-new-role") {
                        viewModel.activeSheet = .createRole
                    }
                )))
            }
        }
        // The checklist has a fixed height, so the sheet's own height comes from it.
        .fittedSheet(minWidth: 400, idealWidth: 440, minHeight: 400)
        .onAppear {
            selected = Set(viewModel.changeManager.draftDefinition(for: principal)?.memberOf ?? [])
        }
    }

    // A membership in a role the list leaves out, such as PostgreSQL's own, stays selected and is not counted.
    private func checkedCount(in roles: [Role]) -> Int {
        roles.count { selected.contains($0.name) }
    }

    // A staged create is not in the server's list yet, and its draft is the create itself.
    private func apply() {
        guard let current = viewModel.changeManager.draftDefinition(for: principal) else { return }

        viewModel.stageAttributes(
            PluginPrincipalDefinition(
                ref: current.ref,
                password: nil,
                canLogin: current.canLogin,
                attributes: current.attributes,
                memberOf: selected.sorted(),
                connectionLimit: current.connectionLimit,
                comment: current.comment
            ),
            for: principal
        )
    }
}

// MARK: - Copy privileges

struct CopyPrivilegesSheet: View {
    // A list read while the sheet is open drops the grants read for the old one, so they are read again.
    private struct SourceRead: Equatable {
        let source: PluginPrincipalRef?
        let listReadAt: Date?
    }

    @ObservedObject var viewModel: UsersRolesViewModel
    let target: PluginPrincipalRef

    @Environment(\.dismiss) private var dismiss

    @State private var filter = ""
    @State private var source: PluginPrincipalRef?

    private var candidates: [PrincipalRow] {
        let rows = viewModel.allPrincipalRows.filter { $0.ref != target }
        guard !filter.isEmpty else { return rows }
        return rows.filter { $0.displayName.localizedCaseInsensitiveContains(filter) }
    }

    private var isSourceLoaded: Bool {
        guard let source else { return false }
        return viewModel.changeManager.hasLoadedGrants(for: source)
    }

    private var sourceError: String? {
        source.flatMap { viewModel.grantsError(for: $0) }
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Copy Privileges"),
            lead: String(format: String(localized: "Copy privileges to %@"), target.displayName)
        ) {
            VStack(spacing: 8) {
                NativeSearchField(text: $filter, placeholder: String(localized: "Filter"))
                if candidates.isEmpty, !filter.isEmpty {
                    UnavailableStateView.search(text: filter)
                } else {
                    List(candidates, selection: $source) { row in
                        Label(row.displayName, systemImage: row.symbolName)
                            .tag(row.ref)
                    }
                    .listStyle(.bordered)
                    .accessibilityLabel(String(localized: "Users & Roles"))
                }
                if let sourceError {
                    NoticeBar(
                        severity: .error,
                        message: String(localized: "Couldn't Load Privileges"),
                        detail: sourceError,
                        actions: [
                            PaneAction(String(localized: "Try Again"), identifier: "usersroles-copy-retry") {
                                Task { await loadSource() }
                            },
                        ]
                    )
                    .accessibilityIdentifier("usersroles-copy-error")
                }
            }
        } auxiliary: {
            if source != nil, !isSourceLoaded, sourceError == nil {
                StatusLine(String(localized: "Reading Privileges…"))
            }
        } actions: {
            Button(String(localized: "Cancel")) { dismiss() }
                .keyboardShortcut(.cancelAction)
                .secondaryActionStyle()
            Button(String(localized: "Copy Privileges")) {
                guard let source else { return }
                viewModel.copyPrivileges(from: source, to: target)
                dismiss()
            }
            .keyboardShortcut(.defaultAction)
            .primaryActionStyle()
            .disabled(source == nil || !isSourceLoaded)
            .accessibilityIdentifier("usersroles-copy-privileges")
        }
        .fittedSheet(minWidth: 400, idealWidth: 440, minHeight: 320, idealHeight: 400)
        .task(id: SourceRead(source: source, listReadAt: viewModel.lastLoadedAt)) {
            await loadSource()
        }
    }

    private func loadSource() async {
        guard let source else { return }
        await viewModel.loadGrants(for: source)
    }
}
