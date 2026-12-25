//
//  LiveMessageTabView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit
import UniformTypeIdentifiers

// A live tab exists only with a live controller, so a tab that has none says so and offers to listen again.
internal struct LiveMessageTabContent: View {
    let tabId: UUID
    var onListenAgain: (@MainActor @Sendable () -> Void)?
    @ObservedObject private var sessions = LiveMessageSessions.shared

    var body: some View {
        if let controller = sessions.controller(forTab: tabId) {
            LiveMessageTabView(controller: controller, onListenAgain: onListenAgain)
        } else {
            StatePane(.empty(PaneState.Empty(
                title: String(localized: "Live Messages Ended"),
                message: nil,
                systemImage: "dot.radiowaves.left.and.right",
                primary: onListenAgain.map { action in
                    PaneAction(String(localized: "Listen Again"), identifier: "live-messages-listen-again", perform: action)
                }
            )))
        }
    }
}

// The tab on the server tools' scaffold (D-25): the subscription and its controls in the pane bar, the messages, newest
// first, and the selected one's payload in the inspector.
internal struct LiveMessageTabView: View {
    @ObservedObject var controller: LiveMessageController
    var onListenAgain: (@MainActor @Sendable () -> Void)?
    @State private var publishChannel = ""
    @State private var publishPayload = ""
    @State private var isPublishing = false
    @State private var publishError: String?

    // Newest first, so an arriving message is in sight without scrolling.
    private var rows: [LiveMessageEntry] {
        controller.shown.reversed()
    }

    private var selection: Binding<Set<LiveMessageEntry.ID>> {
        Binding(get: { controller.selection }, set: { controller.selection = $0 })
    }

    var body: some View {
        ToolScaffold(state: paneState) {
            controlBar
        } content: {
            VStack(spacing: 0) {
                if let ended = endedNotice {
                    ended
                    Divider()
                }
                table
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: 0) {
                if let publishError {
                    Divider()
                    NoticeBar(
                        severity: .error,
                        message: String(format: String(localized: "Couldn't Send to \u{201C}%@\u{201D}"), publishChannel),
                        detail: publishError,
                        onDismiss: { self.publishError = nil }
                    )
                    .accessibilityIdentifier("live-messages-publish-error")
                }
                Divider()
                publishBar
                    .paneBarBackground()
            }
        }
        .onAppear {
            if publishChannel.isEmpty {
                publishChannel = controller.request.channels.first ?? ""
            }
        }
    }

    private var channelsText: String {
        (controller.request.channels + controller.request.patterns).joined(separator: ", ")
    }

    // While nothing has arrived the list says what it waits for, as Console's stream does before its first message.
    private var paneState: PaneState? {
        guard controller.shown.isEmpty else { return nil }
        if !controller.filter.isEmpty {
            return .empty(PaneState.Empty(
                title: String(localized: "No Matches"),
                message: String(format: String(localized: "No message matches \u{201C}%@\u{201D}."), controller.filter),
                systemImage: "line.3.horizontal.decrease.circle",
                primary: PaneAction(String(localized: "Clear Filter"), identifier: "live-messages-clear-filter") {
                    controller.filter = ""
                }
            ))
        }
        switch controller.phase {
        case .connecting:
            return .loading(PaneState.Loading(title: String(localized: "Connecting…")))
        case .live, .reconnecting:
            return .empty(PaneState.Empty(
                title: String(localized: "No Messages"),
                message: String(format: String(localized: "Listening on %@."), channelsText),
                systemImage: "dot.radiowaves.left.and.right"
            ))
        case .ended(let error):
            let listenAgain = onListenAgain.map { action in
                PaneAction(String(localized: "Listen Again"), identifier: "live-messages-listen-again", perform: action)
            }
            if let error {
                return .failed(PaneState.Failure(title: String(localized: "Live Messages Stopped"), message: error, primary: listenAgain))
            }
            return .empty(PaneState.Empty(
                title: String(localized: "Live Messages Ended"),
                message: nil,
                systemImage: "dot.radiowaves.left.and.right",
                primary: listenAgain
            ))
        }
    }

    private var endedNotice: NoticeBar? {
        guard case .ended(let error) = controller.phase, !controller.shown.isEmpty else { return nil }
        let actions = onListenAgain.map { action in
            [PaneAction(String(localized: "Listen Again"), identifier: "live-messages-listen-again", perform: action)]
        } ?? []
        return NoticeBar(
            severity: error == nil ? .info : .error,
            message: error == nil ? String(localized: "Live Messages Ended") : String(localized: "Live Messages Stopped"),
            detail: error,
            actions: actions
        )
    }

    // MARK: - Control bar

    private var controlBar: some View {
        HStack(spacing: 10) {
            status
            Spacer(minLength: 8)
            if controller.isPaused, controller.unseenCount > 0 {
                Text(String(format: String(localized: "%d new"), controller.unseenCount))
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .monospacedDigit()
            }
            Text(ItemCountPhrase.messages(controller.shown.count))
                .font(.callout)
                .foregroundStyle(.secondary)
                .monospacedDigit()
            NativeSearchField(
                text: $controller.filter,
                placeholder: String(localized: "Filter"),
                controlSize: .small,
                accessibilityIdentifier: "live-messages-filter"
            )
            .frame(width: 180)
            Button {
                controller.isPaused ? controller.resume() : controller.pause()
            } label: {
                Label(
                    controller.isPaused ? String(localized: "Resume") : String(localized: "Pause"),
                    systemImage: controller.isPaused ? "play.fill" : "pause.fill"
                )
            }
            .help(controller.isPaused
                ? String(localized: "Show the messages that arrived while paused")
                : String(localized: "Freeze the list; messages keep arriving underneath"))
            Button(String(localized: "Clear")) {
                controller.selection.removeAll()
                controller.clear()
            }
            Button(String(localized: "Copy")) { copy() }
                .disabled(controller.shown.isEmpty)
            Button(String(localized: "Export…")) { export() }
                .disabled(controller.shown.isEmpty)
        }
        .controlSize(.small)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .paneBarBackground()
    }

    @ViewBuilder
    private var status: some View {
        switch controller.phase {
        case .connecting:
            StatusLine(String(localized: "Connecting"))
        case .live:
            Label(LiveMessageController.title(for: controller.request), systemImage: "dot.radiowaves.left.and.right")
                .lineLimit(1)
                .truncationMode(.tail)
        case .reconnecting(let reason):
            Label(String(localized: "Reconnecting…"), systemImage: "arrow.triangle.2.circlepath")
                .foregroundStyle(.secondary)
                .help(reason)
        case .ended:
            Label(String(localized: "Stopped"), systemImage: "stop.circle")
                .foregroundStyle(.secondary)
        }
    }

    // MARK: - Table

    @ViewBuilder
    private var table: some View {
        switch controller.kind {
        case .pubSub:
            Table(rows, selection: selection) {
                timeColumn
                textColumn(.channel)
                textColumn(.pattern)
                textColumn(.payload)
            }
            .accessibilityLabel(String(localized: "Live Messages"))
            .onCopyCommand { copyProviders() }
        case .topics:
            Table(rows, selection: selection) {
                timeColumn
                textColumn(.channel)
                textColumn(.partition)
                textColumn(.offset)
                textColumn(.key)
                textColumn(.payload)
            }
            .accessibilityLabel(String(localized: "Live Messages"))
            .onCopyCommand { copyProviders() }
        case .notifications:
            channelTable
        @unknown default:
            channelTable
        }
    }

    private var channelTable: some View {
        Table(rows, selection: selection) {
            timeColumn
            textColumn(.channel)
            textColumn(.payload)
        }
        .accessibilityLabel(String(localized: "Live Messages"))
        .onCopyCommand { copyProviders() }
    }

    private var timeColumn: TableColumn<LiveMessageEntry, Never, Text, Text> {
        TableColumn(LiveMessageExport.Column.time.title) { entry in
            Text(entry.message.map { $0.timestamp.formatted(.dateTime.hour().minute().second().secondFraction(.fractional(3))) } ?? "")
                .monospacedDigit()
        }
    }

    private func textColumn(_ column: LiveMessageExport.Column) -> TableColumn<LiveMessageEntry, Never, Text, Text> {
        TableColumn(column.title) { entry in
            let text = Text(LiveMessageExport.value(of: column, in: entry))
            if entry.message == nil {
                return text.foregroundColor(.secondary).italic()
            }
            return text
        }
    }

    // MARK: - Publish

    private var publishBar: some View {
        HStack(spacing: 8) {
            Text(LiveMessageKindText.publishTitle(controller.kind))
                .font(.callout.weight(.medium))
                .foregroundStyle(.secondary)
            TextField(LiveMessageKindText.channelsLabel(controller.kind), text: $publishChannel)
                .frame(width: 160)
                .accessibilityIdentifier("live-messages-publish-channel")
            TextField(String(localized: "Payload"), text: $publishPayload)
                .onSubmit { send() }
                .accessibilityIdentifier("live-messages-publish-payload")
            Button(String(localized: "Send")) { send() }
                .disabled(!controller.canPublish || isPublishing
                    || publishChannel.trimmingCharacters(in: .whitespaces).isEmpty)
                .help(controller.isReadOnly ? String(localized: "Safe Mode is read-only for this connection.") : "")
        }
        .controlSize(.small)
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
    }

    private func send() {
        let channel = publishChannel.trimmingCharacters(in: .whitespaces)
        guard controller.canPublish, !isPublishing, !channel.isEmpty else { return }
        let payload = publishPayload
        isPublishing = true
        publishError = nil
        Task {
            do {
                try await controller.publish(payload, to: channel)
                publishPayload = ""
            } catch {
                publishError = GatedOperationFailure(error).message
            }
            isPublishing = false
        }
    }

    // MARK: - Copy and export

    private var selectedOrAll: [LiveMessageEntry] {
        let chosen = controller.shown.filter { controller.selection.contains($0.id) }
        return chosen.isEmpty ? controller.shown : chosen
    }

    private func copy() {
        ClipboardService.shared.writeText(LiveMessageExport.tsv(selectedOrAll, kind: controller.kind))
    }

    private func copyProviders() -> [NSItemProvider] {
        [NSItemProvider(object: LiveMessageExport.tsv(selectedOrAll, kind: controller.kind) as NSString)]
    }

    private func export() {
        let text = LiveMessageExport.csv(controller.shown, kind: controller.kind)
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.commaSeparatedText]
        panel.nameFieldStringValue = "live-messages.csv"
        guard let window = NSApp.keyWindow else { return }
        panel.beginSheetModal(for: window) { response in
            guard response == .OK, let url = panel.url else { return }
            do {
                try Data(text.utf8).write(to: url, options: .atomic)
            } catch {
                AlertHelper.showError(
                    error,
                    title: String(localized: "Couldn't Export Messages"),
                    window: window
                )
            }
        }
    }
}
