import SwiftUI
import TableProPluginKit

// MARK: - Create

// Up to four fields, so labels with colons in columns (design.md, Field style); every field takes the same bezel so
// the values share one leading edge.
struct CreatePrincipalSheet: View {
    @ObservedObject var viewModel: UsersRolesViewModel
    @Environment(\.dismiss) private var dismiss

    @State private var name = ""
    @State private var host = "%"
    @State private var password = ""
    @State private var isRole: Bool

    init(viewModel: UsersRolesViewModel, startsAsRole: Bool = false) {
        self.viewModel = viewModel
        _isRole = State(initialValue: startsAsRole)
    }

    private var trimmedName: String {
        name.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var duplicateName: Bool {
        viewModel.principalRows.contains { $0.info.ref.name == trimmedName }
    }

    private var isValid: Bool {
        !trimmedName.isEmpty && !duplicateName && (isRole || !password.isEmpty)
    }

    var body: some View {
        DialogScaffold(
            isRole ? String(localized: "New Role") : String(localized: "New User"),
            primary: DialogAction(
                isRole ? String(localized: "Create Role") : String(localized: "Create User"),
                isEnabled: isValid,
                identifier: "usersroles-create"
            ) {
                viewModel.createPrincipal(definition())
                dismiss()
            },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            Form {
                if viewModel.capabilities.roleMembership {
                    Picker(String(localized: "Kind:"), selection: $isRole) {
                        Text("User").tag(false)
                        Text("Role").tag(true)
                    }
                    .pickerStyle(.segmented)
                    .fixedSize()
                }

                TextField(String(localized: "Name:"), text: $name, prompt: Text(String(localized: "Required")))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityIdentifier("usersroles-create-name")

                if duplicateName, !trimmedName.isEmpty {
                    LabeledContent("") {
                        NoticeLabel(String(localized: "A user or role with this name already exists."), severity: .error)
                            .font(.callout)
                    }
                }

                if viewModel.capabilities.hostScoping {
                    TextField(String(localized: "Host:"), text: $host, prompt: Text(verbatim: "%"))
                        .textFieldStyle(.roundedBorder)
                    LabeledContent("") {
                        Text("Use % to allow any host.")
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                }

                if !isRole {
                    LabeledContent(String(localized: "Password:")) {
                        NewPasswordField(password: $password, prompt: String(localized: "Required"))
                    }
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 420, idealWidth: 480)
        .accessibilityIdentifier("usersroles-create-sheet")
    }

    private func definition() -> PluginPrincipalDefinition {
        PluginPrincipalDefinition(
            ref: PluginPrincipalRef(
                name: trimmedName,
                host: viewModel.capabilities.hostScoping ? host : nil
            ),
            password: password.isEmpty ? nil : password,
            canLogin: !isRole
        )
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
    @ObservedObject var viewModel: UsersRolesViewModel
    let principal: PluginPrincipalRef

    @Environment(\.dismiss) private var dismiss

    @State private var filter = ""
    @State private var selected: Set<String> = []

    private var roles: [String] {
        let names = viewModel.changeManager.principals
            .filter { $0.isRole && $0.ref != principal }
            .map(\.ref.name)
        guard !filter.isEmpty else { return names }
        return names.filter { $0.localizedCaseInsensitiveContains(filter) }
    }

    private var hasRoles: Bool {
        viewModel.changeManager.principals.contains { $0.isRole && $0.ref != principal }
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
                VStack(spacing: 8) {
                    NativeSearchField(text: $filter, placeholder: String(localized: "Filter Roles"))
                    List(roles, id: \.self) { role in
                        Toggle(role, isOn: binding(for: role))
                            .toggleStyle(.checkbox)
                    }
                    .listStyle(.bordered)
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
        .fittedSheet(minWidth: 400, idealWidth: 440, minHeight: 320, idealHeight: 400)
        .onAppear {
            let current = viewModel.changeManager.pendingAlters[principal]?.memberOf
                ?? viewModel.selectedPrincipal?.memberOf
                ?? []
            selected = Set(current)
        }
    }

    private func binding(for role: String) -> Binding<Bool> {
        Binding(
            get: { selected.contains(role) },
            set: { isOn in
                if isOn {
                    selected.insert(role)
                } else {
                    selected.remove(role)
                }
            }
        )
    }

    private func apply() {
        guard let info = viewModel.changeManager.principals.first(where: { $0.ref == principal })
        else { return }

        let current = viewModel.changeManager.pendingAlters[principal]
            ?? PrincipalChangeManager.definition(from: info)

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
    @ObservedObject var viewModel: UsersRolesViewModel
    let target: PluginPrincipalRef

    @Environment(\.dismiss) private var dismiss

    @State private var filter = ""
    @State private var source: PluginPrincipalRef?

    private var candidates: [PrincipalRow] {
        let rows = viewModel.principalRows.filter { $0.ref != target }
        guard !filter.isEmpty else { return rows }
        return rows.filter { $0.displayName.localizedCaseInsensitiveContains(filter) }
    }

    private var isSourceLoaded: Bool {
        guard let source else { return false }
        return viewModel.changeManager.hasLoadedGrants(for: source)
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Copy Privileges"),
            lead: String(format: String(localized: "Copy privileges to %@"), target.displayName)
        ) {
            VStack(spacing: 8) {
                NativeSearchField(text: $filter, placeholder: String(localized: "Filter"))
                List(candidates, selection: $source) { row in
                    Label(row.displayName, systemImage: row.symbolName)
                        .tag(row.ref)
                }
                .listStyle(.bordered)
            }
        } auxiliary: {
            if source != nil, !isSourceLoaded {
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
        .task(id: source) {
            guard let source else { return }
            await viewModel.loadGrants(for: source)
        }
    }
}
