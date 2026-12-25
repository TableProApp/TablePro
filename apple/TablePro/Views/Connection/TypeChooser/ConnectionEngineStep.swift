//
//  ConnectionEngineStep.swift
//  TablePro
//

import AppKit
import SwiftUI

struct ConnectionEngineStep: View {
    // Why the step is up: a new connection, or a change of an existing connection's engine.
    enum Purpose {
        case newConnection
        case changeType

        var title: String {
            switch self {
            case .newConnection: String(localized: "New Connection")
            case .changeType: String(localized: "Change Database Type")
            }
        }

        var lead: String {
            switch self {
            case .newConnection: String(localized: "Choose the kind of database, or paste a connection URL.")
            case .changeType: String(localized: "Choose another kind of database, or paste a connection URL.")
            }
        }
    }

    private let purpose: Purpose
    private let onContinue: (DatabaseType) -> Void
    private let onUseURL: (ParsedConnectionURL) -> Void
    private let onImportFromURL: () -> Void
    private let onCancel: () -> Void

    @StateObject private var model: DatabaseTypeChooserModel
    // Continue's title follows whether the selected driver is installed.
    @ObservedObject private var pluginManager = PluginManager.shared

    init(
        purpose: Purpose = .newConnection,
        initialType: DatabaseType?,
        onContinue: @escaping (DatabaseType) -> Void,
        onUseURL: @escaping (ParsedConnectionURL) -> Void,
        onImportFromURL: @escaping () -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.purpose = purpose
        self.onContinue = onContinue
        self.onUseURL = onUseURL
        self.onImportFromURL = onImportFromURL
        self.onCancel = onCancel
        // Seeded once per step identity, so a re-render with the same initialType keeps the user's pick.
        _model = StateObject(wrappedValue: {
            let model = DatabaseTypeChooserModel()
            model.preselect(initialType)
            return model
        }())
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            urlNotice
            content
            footer
        }
        .background {
            WindowAccessor { window in
                model.hostWindow = window
            }
        }
    }

    private var header: some View {
        ConnectionStepHeader(title: purpose.title, lead: purpose.lead) {
            // The field editor eats arrows before onMoveCommand sees them, so the delegate hands them over.
            // onSubmit stays unwired: Return already reaches Continue's .defaultAction.
            NativeSearchField(
                text: $model.searchText,
                placeholder: String(localized: "Search"),
                controlSize: .large,
                onMoveUp: { model.moveHighlight(by: -1) },
                onMoveDown: { model.moveHighlight(by: 1) },
                focusOnAppear: true,
                accessibilityIdentifier: "database-type-chooser-search"
            )
            .frame(width: 220)
        }
    }

    @ViewBuilder
    private var urlNotice: some View {
        if let parsed = model.detectedURL, let name = model.detectedEngineName {
            NoticeBar(
                severity: .info,
                message: String(format: String(localized: "Detected %@ URL"), name),
                actions: [
                    PaneAction(String(localized: "Use URL"), identifier: "connection-engine-use-url") {
                        model.dropPendingContinue()
                        onUseURL(parsed)
                    }
                ],
                onDismiss: { model.dismissDetectedURL() }
            )
            .padding(.horizontal)
            .padding(.bottom, 8)
        }
    }

    @ViewBuilder
    private var content: some View {
        let groups = model.groups
        if groups.isEmpty {
            UnavailableStateView.search(text: model.searchText)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            ScrollViewReader { proxy in
                // The section name is an untagged row rather than a section header: a header pins to the top as a
                // translucent bar, and the rows scrolling under it smeared through.
                List(selection: $model.highlightedType) {
                    ForEach(groups, id: \.section) { group in
                        Section {
                            Text(verbatim: group.section.title)
                                .font(.subheadline.weight(.semibold))
                                .foregroundStyle(.secondary)
                                .accessibilityAddTraits(.isHeader)
                                .listRowSeparator(.hidden)
                            ForEach(group.engines, id: \.type) { engine in
                                ConnectionEngineRow(engine: engine, install: model.installs[engine.type]) {
                                    startInstall(engine.type)
                                }
                                .tag(engine.type)
                                .id(engine.type)
                                .listRowSeparator(.hidden)
                            }
                        }
                    }
                }
                .listStyle(.inset)
                .accessibilityLabel(String(localized: "Database Type"))
                .contextMenu(forSelectionType: DatabaseType.self) { _ in
                    EmptyView()
                } primaryAction: { selection in
                    if let type = selection.first {
                        proceed(with: type)
                    }
                }
                // Paste into the search field goes through its own text; this takes it while the list has focus.
                .pasteDestination(for: String.self) { strings in
                    if let text = strings.first {
                        model.receivePaste(text)
                    }
                } validator: { strings in
                    strings.filter { ConnectionURLDetection.detect(in: $0) != nil }
                }
                .onAppear {
                    if let highlighted = model.highlightedType {
                        proxy.scrollTo(highlighted, anchor: .center)
                    }
                }
                .onChange(of: model.highlightedType) { highlighted in
                    guard let highlighted else { return }
                    proxy.scrollTo(highlighted)
                }
            }
        }
    }

    private var footer: some View {
        DialogFooter {
            Button {
                model.dropPendingContinue()
                onImportFromURL()
            } label: {
                Label(String(localized: "Import from URL…"), systemImage: "link")
            }
            .secondaryActionStyle()
            .help(String(localized: "Paste a connection URL to detect type and pre-fill fields"))
        } actions: {
            DialogButtons(
                primary: DialogAction(continueTitle, isEnabled: canContinue) {
                    if let type = model.highlightedType {
                        proceed(with: type)
                    }
                },
                // An install left running after Cancel must not move the closed step on when it lands.
                cancel: DialogAction(String(localized: "Cancel")) {
                    model.dropPendingContinue()
                    onCancel()
                }
            )
        }
        .controlSize(.large)
        .padding()
    }

    private var canContinue: Bool {
        model.highlightedType != nil && model.pendingContinue == nil
    }

    // The button says when going on downloads a driver first.
    private var continueTitle: String {
        guard let type = model.highlightedType, model.needsInstall(type) else {
            return String(localized: "Continue")
        }
        return String(localized: "Install and Continue")
    }

    private func proceed(with type: DatabaseType) {
        guard model.pendingContinue == nil else { return }
        guard model.needsInstall(type) else {
            go(with: type)
            return
        }
        model.continueAfterInstall(type)
        if model.installs[type] == nil {
            startInstall(type)
        }
    }

    private func startInstall(_ type: DatabaseType) {
        Task {
            let installed = await model.install(type)
            if installed, model.takePendingContinue(for: type) {
                go(with: type)
            }
        }
    }

    // Continue on the engine a detected URL names goes on with the URL, so Return after a paste keeps what was pasted.
    private func go(with type: DatabaseType) {
        if let parsed = model.detectedURL, parsed.type == type {
            onUseURL(parsed)
        } else {
            onContinue(type)
        }
    }
}

// A step's title and lead line, with the step's own control trailing.
struct ConnectionStepHeader<Accessory: View>: View {
    let title: String
    let lead: String
    @ViewBuilder let accessory: () -> Accessory

    var body: some View {
        HStack(alignment: .top, spacing: 16) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: title)
                    .font(.title.bold())
                    .accessibilityAddTraits(.isHeader)
                Text(verbatim: lead)
                    .font(.title3)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 16)
            accessory()
        }
        .padding()
    }
}

struct ConnectionEngineRow: View {
    @ObservedObject private var pluginManager = PluginManager.shared
    let engine: ConnectionEngine
    let install: PluginInstallRun?
    let onInstall: () -> Void

    var body: some View {
        HStack(spacing: 12) {
            ConnectionTile(type: engine.type, identityColor: nil, size: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: engine.name)
                if let detail = engine.detail {
                    Text(verbatim: detail)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }
            }
            .accessibilityElement(children: .combine)
            Spacer(minLength: 12)
            trailing
        }
        .padding(.vertical, 4)
        .accessibilityElement(children: .contain)
    }

    @ViewBuilder
    private var trailing: some View {
        if let install {
            ConnectionEngineInstallProgress(install: install)
        } else if needsInstall {
            Button(String(localized: "Install")) {
                onInstall()
            }
            .secondaryActionStyle()
            .accessibilityLabel(String(format: String(localized: "Install %@"), engine.name))
        }
    }

    private var needsInstall: Bool {
        DatabaseTypeInstallCheck.requirement(
            isInstalled: pluginManager.isDriverInstalled(for: engine.type),
            isDownloadable: engine.type.isDownloadablePlugin
        ) == .install
    }
}

private struct ConnectionEngineInstallProgress: View {
    @ObservedObject var install: PluginInstallRun

    var body: some View {
        HStack(spacing: 8) {
            bar
                .frame(width: 96)
                .accessibilityLabel(install.display.message)
            if install.canCancel {
                Button {
                    install.cancel()
                } label: {
                    Image(systemName: "xmark.circle.fill")
                        .symbolRenderingMode(.hierarchical)
                        .iconControlArea()
                }
                .buttonStyle(.borderless)
                .help(String(localized: "Cancel Install"))
                .accessibilityLabel(String(localized: "Cancel Install"))
            }
        }
        .help(install.display.message)
    }

    @ViewBuilder
    private var bar: some View {
        if let fraction = install.display.fraction {
            ProgressView(value: min(max(fraction, 0), 1))
                .progressViewStyle(.linear)
        } else {
            ProgressView()
                .progressViewStyle(.linear)
        }
    }
}
