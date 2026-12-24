import SwiftUI
import TableProPluginKit

struct AWSDiscoveryConfigurationStep: View {
    @ObservedObject var session: AWSDiscoverySession
    let onStart: () -> Void
    let onCancel: () -> Void

    @State private var regionQuery = ""
    // Read once when the step opens: the regions chosen then lead the list and stay put while boxes are ticked.
    @State private var leadingRegionIds: Set<String> = []

    // Names what RDSDiscoveryClient searches.
    static var lead: String {
        String(localized: "TablePro lists the RDS and Aurora databases a profile can reach in the regions you choose.")
    }

    var body: some View {
        DialogScaffold(
            String(localized: "Import from AWS"),
            lead: Self.lead
        ) {
            Form {
                Section(String(localized: "Profile")) {
                    AWSProfileField(
                        placeholder: "default",
                        accessibilityIdentifier: "aws-import-profile",
                        value: $session.profileName
                    )
                    Text(profileDescription)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                Section {
                    TextField(String(localized: "Filter Regions"), text: $regionQuery, prompt: Text("Filter"))
                        .labelsHidden()
                    List(filteredRegions) { region in
                        Toggle(isOn: binding(for: region)) {
                            HStack(spacing: 6) {
                                Text(region.displayName)
                                Text(verbatim: region.id)
                                    .foregroundStyle(.secondary)
                            }
                        }
                        .toggleStyle(.checkbox)
                    }
                    .listStyle(.bordered(alternatesRowBackgrounds: false))
                    .accessibilityLabel(String(localized: "Regions"))
                    .frame(minHeight: 160, idealHeight: 220)
                } header: {
                    HStack {
                        Text("Regions")
                        Spacer()
                        Text(selectionSummary)
                            .foregroundStyle(.secondary)
                    }
                }
                Section(String(localized: "Authentication")) {
                    Picker(String(localized: "Authentication"), selection: $session.authenticationMode) {
                        Text("AWS IAM").tag(AWSDiscoveryAuthentication.Mode.iam)
                        Text("Password").tag(AWSDiscoveryAuthentication.Mode.password)
                    }
                    .pickerStyle(.segmented)
                    .labelsHidden()
                    Text(authenticationDescription)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                if let failure = session.credentialFailure {
                    Section {
                        credentialFailureView(failure)
                    }
                }
            }
            .formStyle(.grouped)
        } actions: {
            DialogButtons(
                primary: DialogAction(
                    String(localized: "Continue"),
                    isEnabled: session.canStart,
                    identifier: "aws-import-continue",
                    perform: { onStart() }
                ),
                cancel: DialogAction(String(localized: "Cancel")) { onCancel() }
            )
        }
        .onAppear { leadingRegionIds = Set(session.selectedRegionIds) }
        .onChange(of: session.selectedRegionIds) { ids in
            if leadingRegionIds.isEmpty { leadingRegionIds = Set(ids) }
        }
    }

    private func credentialFailureView(_ failure: AWSDiscoverySession.CredentialFailure) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            NoticeLabel(failure.message, severity: .error)
                .font(.callout)
                .lineLimit(3)
                .textSelection(.enabled)
                .help(failure.message)
            Spacer()
            if failure.canSignIn {
                Button(String(localized: "Sign In with Browser…")) {
                    Task { await session.signIn() }
                }
                .disabled(session.isSigningIn)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var selectableRegions: [AWSRegion] {
        let known = Set(AWSRegionCatalog.all.map(\.id))
        let custom = session.selectedRegionIds
            .filter { !known.contains($0) }
            .compactMap { AWSRegionCatalog.regionOrCustom(id: $0) }
        return custom + AWSRegionCatalog.all
    }

    private var filteredRegions: [AWSRegion] {
        let query = regionQuery.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let ordered = Self.leadingFirst(selectableRegions, leading: leadingRegionIds)
        guard !query.isEmpty else { return ordered }
        return ordered.filter {
            $0.id.contains(query) || $0.displayName.lowercased().contains(query)
        }
    }

    static func leadingFirst(_ regions: [AWSRegion], leading: Set<String>) -> [AWSRegion] {
        regions.filter { leading.contains($0.id) } + regions.filter { !leading.contains($0.id) }
    }

    private var selectionSummary: String {
        session.selectedRegionIds.isEmpty
            ? String(localized: "None selected")
            : String(format: String(localized: "%d selected"), session.selectedRegionIds.count)
    }

    private var profileDescription: String {
        switch session.profileKind {
        case .singleSignOn:
            return String(localized: "Signs in with IAM Identity Center.")
        case .assumeRole:
            return String(localized: "Assumes a role from its source profile.")
        case .accessKey:
            return String(localized: "Uses the access key stored in ~/.aws/credentials.")
        case .credentialProcess:
            return String(localized: "Runs the profile's credential_process command.")
        case .webIdentity:
            return String(localized: "Signs in with a web identity token, which is not supported yet.")
        case .unknown:
            return String(localized: "Pick a profile from ~/.aws/config or ~/.aws/credentials.")
        @unknown default:
            return String(localized: "Pick a profile from ~/.aws/config or ~/.aws/credentials.")
        }
    }

    private var authenticationDescription: String {
        switch session.authenticationMode {
        case .iam:
            return String(localized: "Imported connections use AWS IAM where the database has it enabled, and ask for a password where it does not.")
        case .password:
            return String(localized: "Imported connections ask for a password on first connect.")
        }
    }

    private func binding(for region: AWSRegion) -> Binding<Bool> {
        Binding(
            get: { session.selectedRegionIds.contains(region.id) },
            set: { isSelected in
                if isSelected {
                    guard !session.selectedRegionIds.contains(region.id) else { return }
                    session.selectedRegionIds.append(region.id)
                } else {
                    session.selectedRegionIds.removeAll { $0 == region.id }
                }
            }
        )
    }
}
