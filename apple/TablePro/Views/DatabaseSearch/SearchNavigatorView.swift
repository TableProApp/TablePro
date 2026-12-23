import SwiftUI

// The Search navigator: one value looked for across the tables of a database, each table that holds it listed once.
// Its results stay while the user opens them, so it is a navigator rather than a sheet.
struct SearchNavigatorView: View {
    // Unobserved: the navigator reads its session from `SearchNavigatorModel` and only calls actions on the coordinator.
    let coordinator: MainContentCoordinator
    let database: String?

    @ObservedObject private var model: SearchNavigatorModel

    init(coordinator: MainContentCoordinator, database: String?) {
        self.coordinator = coordinator
        self.database = database
        self.model = coordinator.searchNavigator
    }

    var body: some View {
        Group {
            if !coordinator.canSearchDatabase {
                UnavailableStateView {
                    Label(String(localized: "Search Is Not Available"), systemImage: "magnifyingglass")
                } description: {
                    Text("This connection's database cannot be searched table by table.")
                }
            } else if let session = model.session {
                SearchNavigatorContent(session: session, model: model) { result in
                    coordinator.openDatabaseSearchResult(result, in: session)
                }
            } else {
                Color.clear
            }
        }
        // A switch of database moves an idle search along with it; a search with results stays where it ran.
        .task(id: database) {
            guard coordinator.canSearchDatabase else { return }
            _ = coordinator.searchNavigatorSession()
        }
    }
}

private struct SearchNavigatorContent: View {
    @ObservedObject var session: DatabaseSearchSession
    @ObservedObject var model: SearchNavigatorModel
    let onOpen: (DatabaseSearchTableResult) -> Void

    @State private var showsTablePicker = false

    var body: some View {
        VStack(spacing: 0) {
            bar
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .task(id: session.id) {
            await session.loadTablesIfNeeded()
        }
        .onAppear { model.markFocusHandled() }
        .onChange(of: model.focusRequest) { _ in model.markFocusHandled() }
    }

    private var bar: some View {
        VStack(alignment: .leading, spacing: 4) {
            NativeSearchField(
                text: $session.options.term,
                placeholder: String(localized: "Search Database"),
                controlSize: .small,
                onSubmit: { session.start() },
                focusOnAppear: model.hasUnhandledFocusRequest,
                focusTrigger: model.focusRequest,
                accessibilityIdentifier: "database-search-term"
            )
            HStack(spacing: 4) {
                matchMenu
                Spacer(minLength: 4)
                scopeMenu
            }
            .controlSize(.small)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }

    // Xcode's Find navigator puts its match and scope pop-ups under the field the same way.
    private var matchMenu: some View {
        Menu {
            Picker(String(localized: "Match"), selection: $session.options.matchMode) {
                ForEach(DatabaseSearchMatchMode.allCases) { mode in
                    Text(mode.displayName).tag(mode)
                }
            }
            .pickerStyle(.inline)
            Divider()
            Toggle(String(localized: "Match Case"), isOn: $session.options.isCaseSensitive)
                .disabled(!session.caseMatching.isAdjustable)
            if let reason = session.caseMatching.fixedReason {
                Text(reason)
            }
            Toggle(String(localized: "Include Binary Columns"), isOn: $session.options.includesBinaryColumns)
        } label: {
            Text(matchTitle)
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .help(String(localized: "Match Options"))
        .accessibilityValue(matchTitle)
        .accessibilityIdentifier("database-search-match")
        .menuAccessibilityLabel(String(localized: "Match Options"))
    }

    private var matchTitle: String {
        guard session.options.isCaseSensitive, session.caseMatching.isAdjustable else {
            return session.options.matchMode.displayName
        }
        return String(format: String(localized: "%@, Match Case"), session.options.matchMode.displayName)
    }

    private var scopeMenu: some View {
        Menu {
            Picker(String(localized: "Scope"), selection: scopeBinding) {
                Text("All Tables").tag(DatabaseSearchScope.allTables)
                if session.schemas.count > 1 {
                    ForEach(session.schemas, id: \.self) { schema in
                        Text(schema).tag(DatabaseSearchScope.schema(schema))
                    }
                }
                if session.scope == .chosenTables {
                    Text(session.scopeTitle).tag(DatabaseSearchScope.chosenTables)
                }
            }
            .pickerStyle(.inline)
            Divider()
            Button(String(localized: "Choose Tables…")) { showsTablePicker = true }
        } label: {
            Text(session.scopeTitle)
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
        .disabled(session.catalogState != .loaded)
        .help(String(localized: "Tables to Search"))
        .accessibilityValue(session.scopeTitle)
        .accessibilityIdentifier("database-search-scope")
        .menuAccessibilityLabel(String(localized: "Tables to Search"))
        .popover(isPresented: $showsTablePicker, arrowEdge: .bottom) {
            DatabaseSearchTableListView(session: session)
                .frame(width: DatabaseSearchTableListSizing.width)
        }
    }

    private var scopeBinding: Binding<DatabaseSearchScope> {
        Binding(
            get: { session.scope },
            set: { session.applyScope($0) }
        )
    }

    @ViewBuilder
    private var content: some View {
        if case .failed(let message) = session.catalogState {
            UnavailableStateView {
                Label(String(localized: "Cannot Read the Tables"), systemImage: "exclamationmark.triangle")
            } description: {
                RevealedTextView(message)
            } actions: {
                Button(String(localized: "Try Again")) { Task { await session.loadTablesIfNeeded() } }
            }
        } else if session.catalogState == .loaded, session.targets.isEmpty {
            UnavailableStateView {
                Label(String(localized: "No Tables"), systemImage: "tray")
            } description: {
                Text("This database reports no tables to search.")
            }
        } else if session.step == .configuring {
            UnavailableStateView {
                Label(String(localized: "Search Database"), systemImage: "magnifyingglass")
            } description: {
                Text(String(
                    format: String(localized: "Type a value and press Return to find the tables of %@ that hold it. Numbers, dates and UUIDs search those columns too."),
                    session.scopeDescription
                ))
            }
        } else {
            DatabaseSearchResultsView(session: session, onOpen: onOpen)
        }
    }
}
