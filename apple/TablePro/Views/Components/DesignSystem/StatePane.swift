//
//  StatePane.swift
//  TablePro
//

import AppKit
import SwiftUI

struct PaneAction: Identifiable {
    enum Role: Equatable {
        case standard
        case destructive
    }

    let title: String
    let systemImage: String?
    let role: Role
    let identifier: String?
    let perform: @MainActor () -> Void

    var id: String { identifier ?? title }

    init(
        _ title: String,
        systemImage: String? = nil,
        role: Role = .standard,
        identifier: String? = nil,
        perform: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.systemImage = systemImage
        self.role = role
        self.identifier = identifier
        self.perform = perform
    }
}

enum PaneState {
    case loading(Loading)
    case empty(Empty)
    case filteredEmpty(subject: String?, clear: @MainActor () -> Void, edit: (@MainActor () -> Void)?)
    case failed(Failure)
    case unavailable(Unavailable)

    struct Loading {
        var title: String
        var detail: String?
        var cancel: PaneAction?
    }

    struct Empty {
        var title: String
        var message: String?
        var systemImage: String
        var primary: PaneAction?
        var secondary: [PaneAction] = []
        var footnote: String?
        var messageIdentifier: String?
    }

    struct Failure {
        var title: String
        var message: String?
        var systemImage = "exclamationmark.triangle"
        var primary: PaneAction?
        var secondary: [PaneAction] = []
        var messageIdentifier: String?
    }

    struct Unavailable {
        var title: String
        var message: String?
        var systemImage: String
        var action: PaneAction?
    }
}

// What a state shows, resolved apart from the view so the standard wording is testable.
struct StatePaneContent {
    enum Kind: Equatable {
        case loading
        case empty
        case filteredEmpty
        case failed
        case unavailable
    }

    let kind: Kind
    let systemImage: String?
    let title: String
    let message: String?
    let primary: PaneAction?
    let secondary: [PaneAction]
    let footnote: String?
    var messageIdentifier: String?

    init(_ state: PaneState) {
        switch state {
        case .loading(let loading):
            kind = .loading
            systemImage = nil
            title = loading.title
            message = loading.detail
            primary = loading.cancel
            secondary = []
            footnote = nil
        case .empty(let empty):
            kind = .empty
            systemImage = empty.systemImage
            title = empty.title
            message = empty.message
            primary = empty.primary
            secondary = empty.secondary
            footnote = empty.footnote
            messageIdentifier = empty.messageIdentifier
        case let .filteredEmpty(subject, clear, edit):
            kind = .filteredEmpty
            systemImage = "line.3.horizontal.decrease.circle"
            title = String(localized: "No Matching Rows")
            message = subject.map { String(format: String(localized: "No rows in %@ match the filter."), $0) }
                ?? String(localized: "No rows match the filter.")
            primary = PaneAction(String(localized: "Clear Filter"), identifier: "state-pane-clear-filter", perform: clear)
            secondary = edit.map { [PaneAction(String(localized: "Edit Filter"), identifier: "state-pane-edit-filter", perform: $0)] }
                ?? []
            footnote = nil
        case .failed(let failure):
            kind = .failed
            systemImage = failure.systemImage
            title = failure.title
            message = failure.message
            primary = failure.primary
            secondary = failure.secondary
            footnote = nil
            messageIdentifier = failure.messageIdentifier
        case .unavailable(let unavailable):
            kind = .unavailable
            systemImage = unavailable.systemImage
            title = unavailable.title
            message = unavailable.message
            primary = unavailable.action
            secondary = []
            footnote = nil
        }
    }

    var actions: [PaneAction] {
        (primary.map { [$0] } ?? []) + secondary
    }

    // The title and its cause as one sentence, the way VoiceOver reads a system unavailable view.
    var accessibilityLabel: String {
        [title, message].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

// The one view for an empty, filtered-empty, loading, failed or unavailable pane.
struct StatePane: View {
    private let content: StatePaneContent

    init(_ state: PaneState) {
        content = StatePaneContent(state)
    }

    var body: some View {
        switch content.kind {
        case .loading:
            loading
        case .empty, .filteredEmpty, .failed, .unavailable:
            StatePaneLayout {
                if let systemImage = content.systemImage {
                    Label(content.title, systemImage: systemImage)
                } else {
                    Text(content.title)
                }
            } description: {
                if let message = content.message {
                    Text(message)
                        .textSelection(.enabled)
                        .identified(by: content.messageIdentifier)
                }
            } actions: {
                actionStack
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(content.accessibilityLabel)
        }
    }

    // Apple documents the unavailable view for a settled state, so work in flight is assembled here. The
    // stack is there before the reveal: with nothing on screen SwiftUI cancels the `.task` a caller put on this pane.
    private var loading: some View {
        ZStack {
            LoadingReveal(isActive: true) {
                VStack(spacing: 10) {
                    ProgressView()
                        .controlSize(.regular)
                        .accessibilityHidden(true)
                    Text(content.title)
                        .font(.title3)
                    if let message = content.message {
                        Text(message)
                            .font(.callout)
                            .foregroundStyle(.secondary)
                    }
                    if let cancel = content.primary {
                        StatePaneButton(action: cancel, isPrimary: false)
                            .padding(.top, 6)
                    }
                }
                .multilineTextAlignment(.center)
                .accessibilityElement(children: .contain)
                .accessibilityLabel(content.accessibilityLabel)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    // No default-action key: a pane sits beside a grid or editor that owns Return.
    @ViewBuilder
    private var actionStack: some View {
        if !content.actions.isEmpty || content.footnote != nil {
            VStack(spacing: 10) {
                // The system view's action column is about 360pt on macOS 27, so a row that overflows it stacks instead.
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 12) {
                        secondaryButtons
                        primaryButton
                    }
                    VStack(spacing: 8) {
                        primaryButton
                        secondaryButtons
                    }
                }
                .heroControlSize()
                if let footnote = content.footnote {
                    Text(footnote)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }
}

private extension StatePane {
    var secondaryButtons: some View {
        ForEach(content.secondary) { action in
            StatePaneButton(action: action, isPrimary: false)
        }
    }

    @ViewBuilder
    var primaryButton: some View {
        if let primary = content.primary {
            StatePaneButton(action: primary, isPrimary: true)
        }
    }
}

private struct StatePaneButton: View {
    let action: PaneAction
    let isPrimary: Bool

    var body: some View {
        let button = Button(role: action.role == .destructive ? .destructive : nil) {
            action.perform()
        } label: {
            if let systemImage = action.systemImage {
                Label(action.title, systemImage: systemImage)
            } else {
                Text(action.title)
            }
        }

        if isPrimary {
            button.primaryActionStyle().identified(by: action.identifier)
        } else {
            button.secondaryActionStyle().identified(by: action.identifier)
        }
    }
}

extension View {
    // An empty identifier would still replace the one the control derives from its title.
    @ViewBuilder
    func identified(by identifier: String?) -> some View {
        if let identifier {
            accessibilityIdentifier(identifier)
        } else {
            self
        }
    }
}

// The layout every state shares: the system unavailable view from macOS 14, the same arrangement before it.
struct StatePaneLayout<Label: View, Description: View, Actions: View>: View {
    private let label: Label
    private let description: Description
    private let actions: Actions

    init(
        @ViewBuilder label: () -> Label,
        @ViewBuilder description: () -> Description = { EmptyView() },
        @ViewBuilder actions: () -> Actions = { EmptyView() }
    ) {
        self.label = label()
        self.description = description()
        self.actions = actions()
    }

    // The system view hugs its content; a state fills its pane so the background behind it reaches every edge.
    var body: some View {
        if #available(macOS 14.0, *) {
            ContentUnavailableView {
                label
            } description: {
                description
            } actions: {
                actions
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            StatePaneFallbackLayout(label: label, description: description, actions: actions)
        }
    }
}

// The width cap keeps text readable; a row of buttons under it truncated its own titles. A pane too short for all of it
// leaves the symbol out, which carries nothing the title doesn't say.
struct StatePaneFallbackLayout<Label: View, Description: View, Actions: View>: View {
    let label: Label
    let description: Description
    let actions: Actions

    var body: some View {
        ViewThatFits(in: .vertical) {
            column(showsSymbol: true)
            column(showsSymbol: false)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func column(showsSymbol: Bool) -> some View {
        VStack(spacing: 10) {
            VStack(spacing: 10) {
                label
                    .labelStyle(StatePaneFallbackLabelStyle(showsSymbol: showsSymbol))

                description
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.horizontal, 32)
            .frame(maxWidth: 420)

            actions
                .padding(.top, 6)
                .padding(.horizontal, 32)
        }
    }
}

private struct StatePaneFallbackLabelStyle: LabelStyle {
    let showsSymbol: Bool

    func makeBody(configuration: Configuration) -> some View {
        VStack(spacing: 8) {
            if showsSymbol {
                configuration.icon
                    .font(.largeTitle.weight(.light))
                    .imageScale(.large)
                    .foregroundStyle(.secondary)
            }

            configuration.title
                .font(.title3.weight(.semibold))
                .multilineTextAlignment(.center)
        }
    }
}

extension StatePane {
    // For a pane that is AppKit: the state draws in SwiftUI and sizes with its host.
    @MainActor
    static func hostingView(_ state: PaneState) -> NSView {
        let host = NSHostingView(rootView: StatePane(state))
        host.sizingOptions = []
        return host
    }
}
