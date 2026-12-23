//
//  ToolScaffold.swift
//  TablePro
//

import SwiftUI
import TableProUIModels

// How often a tool reads its server again; Off leaves only Refresh.
enum ToolAutoRefreshInterval: Double, CaseIterable, Identifiable {
    case off = 0
    case oneSecond = 1
    case twoSeconds = 2
    case fiveSeconds = 5
    case tenSeconds = 10
    case thirtySeconds = 30

    var id: Double { rawValue }

    var title: String {
        switch self {
        case .off: String(localized: "Off")
        default: Duration.seconds(rawValue).formatted(.units(allowed: [.seconds], width: .wide))
        }
    }
}

struct ToolAutoRefresh {
    @Binding var interval: ToolAutoRefreshInterval
    @Binding var isPaused: Bool
}

struct ToolRefresh {
    var isRefreshing: Bool
    var lastUpdated: Date?
    var identifier: String
    var autoRefresh: ToolAutoRefresh?
    let perform: @MainActor () -> Void

    // "Updated 14:02": the time the last read landed, never the time of the request.
    static func updatedText(_ date: Date) -> String {
        String(
            format: String(localized: "Updated %@", comment: "When a tool last read its server, as in Updated 14:02"),
            date.formatted(date: .omitted, time: .shortened)
        )
    }
}

// The frame every server tool shares: a pane bar with the tool's scope and controls, the refresh controls at its
// trailing end, and the tool's content, or one state in its place.
struct ToolScaffold<Bar: View, Content: View>: View {
    private let state: PaneState?
    private let bar: Bar
    private let content: Content

    // For a tool whose refresh status redraws apart from its content: the bar is a `ToolPaneBar` it builds itself.
    init(state: PaneState? = nil, @ViewBuilder bar: () -> Bar, @ViewBuilder content: () -> Content) {
        self.state = state
        self.bar = bar()
        self.content = content()
    }

    var body: some View {
        VStack(spacing: 0) {
            bar
            Divider()
            Group {
                if let state {
                    StatePane(state)
                } else {
                    content
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

extension ToolScaffold {
    init<Controls: View>(
        scope: String? = nil,
        state: PaneState? = nil,
        refresh: ToolRefresh,
        @ViewBuilder controls: () -> Controls,
        @ViewBuilder content: () -> Content
    ) where Bar == ToolPaneBar<Controls> {
        let controls = controls()
        self.init(state: state) {
            ToolPaneBar(scope: scope, refresh: refresh) { controls }
        } content: {
            content()
        }
    }

    init(
        scope: String? = nil,
        state: PaneState? = nil,
        refresh: ToolRefresh,
        @ViewBuilder content: () -> Content
    ) where Bar == ToolPaneBar<EmptyView> {
        self.init(scope: scope, state: state, refresh: refresh, controls: { EmptyView() }, content: content)
    }
}

struct ToolPaneBar<Controls: View>: View {
    let scope: String?
    let refresh: ToolRefresh
    @ViewBuilder let controls: () -> Controls

    var body: some View {
        HStack(spacing: 8) {
            if let scope {
                Text(verbatim: scope)
                    .font(.callout.weight(.semibold))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityLabel(String(format: String(localized: "Scope: %@"), scope))
            }
            controls()
            Spacer(minLength: 8)
            ToolRefreshControls(refresh: refresh)
        }
        .controlSize(.small)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .paneBarBackground()
        .accessibilityElement(children: .contain)
    }
}

struct ToolRefreshControls: View {
    let refresh: ToolRefresh

    var body: some View {
        HStack(spacing: 8) {
            if showsRefreshing {
                StatusLine(String(localized: "Refreshing"))
            } else if let lastUpdated = refresh.lastUpdated {
                Text(ToolRefresh.updatedText(lastUpdated))
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
            if let autoRefresh = refresh.autoRefresh {
                autoRefreshMenu(autoRefresh)
            }
            Button(String(localized: "Refresh"), systemImage: "arrow.clockwise") {
                refresh.perform()
            }
            .labelStyle(.iconOnly)
            .disabled(refresh.isRefreshing && refresh.autoRefresh == nil)
            .help(String(localized: "Refresh"))
            .accessibilityIdentifier(refresh.identifier)
        }
    }

    // A tool that refreshes on a cycle runs a pass every few seconds: its time stays put through one, and a click
    // during one queues the next pass instead of being refused.
    private var showsRefreshing: Bool {
        refresh.isRefreshing && (refresh.autoRefresh == nil || refresh.lastUpdated == nil)
    }

    // The interval and Pause are settings of one thing, so they share a menu, as a checked list and a toggle.
    private func autoRefreshMenu(_ autoRefresh: ToolAutoRefresh) -> some View {
        Menu {
            Picker(String(localized: "Auto Refresh"), selection: autoRefresh.$interval) {
                ForEach(ToolAutoRefreshInterval.allCases) { interval in
                    Text(interval.title).tag(interval)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
            Divider()
            Toggle(String(localized: "Pause Auto Refresh"), isOn: autoRefresh.$isPaused)
                .disabled(autoRefresh.interval == .off)
        } label: {
            Text(autoRefreshTitle(autoRefresh))
        }
        .fixedSize()
        .help(String(localized: "Auto Refresh"))
        .accessibilityValue(autoRefreshTitle(autoRefresh))
        .accessibilityIdentifier("tool-auto-refresh")
        .menuAccessibilityLabel(String(localized: "Auto Refresh"))
    }

    private func autoRefreshTitle(_ autoRefresh: ToolAutoRefresh) -> String {
        if autoRefresh.interval == .off {
            return String(localized: "Auto Refresh Off")
        }
        if autoRefresh.isPaused {
            return String(localized: "Auto Refresh Paused")
        }
        return String(
            format: String(localized: "Every %@", comment: "Auto refresh interval, as in Every 5 seconds"),
            autoRefresh.interval.title
        )
    }
}

// The title, symbol and wording of one panel's state, so every panel of a tool says it the same way.
struct ToolPanelHeader<Accessory: View>: View {
    let title: String
    let systemImage: String
    var count: Int?
    let state: ToolPanelState
    var retry: (@MainActor () -> Void)?
    @ViewBuilder var accessory: () -> Accessory

    var body: some View {
        HStack(spacing: 6) {
            Label(title, systemImage: systemImage)
                .font(.headline)
            if let count, case .loaded = state {
                Text(count, format: .number)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            Spacer(minLength: 8)
            if case .loaded(let staleFailure?) = state {
                staleNotice(staleFailure)
            }
            accessory()
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .accessibilityElement(children: .contain)
    }

    private func staleNotice(_ message: String) -> some View {
        HStack(spacing: 4) {
            // Merged apart from Try Again, which a merged element would swallow as one more line of text.
            HStack(spacing: 4) {
                Image(systemName: NoticeSeverity.warning.symbolName)
                    .foregroundStyle(NoticeSeverity.warning.tint)
                    .accessibilityHidden(true)
                Text(String(localized: "Couldn't refresh"))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(String(format: String(localized: "Couldn't refresh. %@"), RevealedText(message).plainText))
            if let retry {
                Button(String(localized: "Try Again"), action: retry)
                    .controlSize(.small)
            }
        }
        .help(RevealedText(message).plainText)
        .accessibilityElement(children: .contain)
    }
}

extension ToolPanelHeader where Accessory == EmptyView {
    init(title: String, systemImage: String, count: Int? = nil, state: ToolPanelState, retry: (@MainActor () -> Void)? = nil) {
        self.init(title: title, systemImage: systemImage, count: count, state: state, retry: retry) { EmptyView() }
    }
}

// One line for a panel too short for a state pane: the words, and Try Again when the read failed.
struct ToolPanelInlineState: View {
    let state: ToolPanelState
    let loading: String
    let empty: String
    let retry: @MainActor () -> Void

    var body: some View {
        HStack(spacing: 8) {
            switch state {
            case .loading:
                StatusLine(loading)
            case .empty:
                Text(empty)
                    .foregroundStyle(.secondary)
            case .failed(let message):
                Image(systemName: NoticeSeverity.warning.symbolName)
                    .foregroundStyle(NoticeSeverity.warning.tint)
                    .accessibilityHidden(true)
                Text(verbatim: RevealedText(message).plainText)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                    .textSelection(.enabled)
                Button(String(localized: "Try Again"), action: retry)
                    .controlSize(.small)
                    .accessibilityIdentifier("tool-panel-retry")
            case .loaded:
                EmptyView()
            }
        }
        .font(.callout)
        .padding(.horizontal, 12)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
    }
}
