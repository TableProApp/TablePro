//
//  LiveMessageStartSheet.swift
//  TablePro
//

import SwiftUI
import TableProPluginKit

internal struct LiveMessageStartSheet: View {
    let kind: PluginLiveMessageKind
    let onFinish: @MainActor (PluginLiveSubscriptionRequest?) -> Void

    @State private var channels: String
    @State private var patterns = ""

    init(
        kind: PluginLiveMessageKind,
        suggestedChannel: String,
        onFinish: @escaping @MainActor (PluginLiveSubscriptionRequest?) -> Void
    ) {
        self.kind = kind
        self.onFinish = onFinish
        _channels = State(initialValue: suggestedChannel)
    }

    // Commas or new lines separate names; a name itself may hold spaces.
    nonisolated static func names(in text: String) -> [String] {
        var seen = Set<String>()
        return text
            .split(whereSeparator: { $0 == "," || $0.isNewline })
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty && seen.insert($0).inserted }
    }

    private var request: PluginLiveSubscriptionRequest {
        PluginLiveSubscriptionRequest(
            channels: Self.names(in: channels),
            patterns: kind == .pubSub ? Self.names(in: patterns) : []
        )
    }

    private var canStart: Bool {
        !request.channels.isEmpty || !request.patterns.isEmpty
    }

    // Up to two fields: a columns form with colon labels (design.md, Controls).
    var body: some View {
        DialogScaffold(
            LiveMessageKindText.sheetTitle(kind),
            lead: LiveMessageKindText.sheetNote(kind),
            primary: DialogAction(
                LiveMessageKindText.startTitle(kind),
                isEnabled: canStart,
                identifier: "live-messages-start"
            ) { onFinish(request) },
            cancel: DialogAction(String(localized: "Cancel")) { onFinish(nil) }
        ) {
            Form {
                TextField(
                    LiveMessageKindText.channelsLabel(kind) + ":",
                    text: $channels,
                    prompt: Text(LiveMessageKindText.channelsPrompt(kind))
                )
                .accessibilityIdentifier("live-messages-channels")
                if kind == .pubSub {
                    TextField(String(localized: "Patterns:"), text: $patterns, prompt: Text(verbatim: "news.*"))
                        .accessibilityIdentifier("live-messages-patterns")
                }
            }
            .formStyle(.columns)
        }
        .fittedSheet(minWidth: 440, idealWidth: 480)
    }
}

internal enum LiveMessageKindText {
    static func sheetTitle(_ kind: PluginLiveMessageKind) -> String {
        switch kind {
        case .pubSub: String(localized: "Subscribe to Channels")
        case .topics: String(localized: "Follow Topics")
        case .notifications: String(localized: "Listen for Notifications")
        @unknown default: String(localized: "Listen for Notifications")
        }
    }

    static func channelsLabel(_ kind: PluginLiveMessageKind) -> String {
        kind == .topics ? String(localized: "Topics") : String(localized: "Channels")
    }

    static func destination(_ channel: String, kind: PluginLiveMessageKind) -> String {
        String(
            format: kind == .topics ? String(localized: "Topic: %@") : String(localized: "Channel: %@"),
            channel
        )
    }

    // As Console names its own: Start Listening for the command that begins the stream.
    static func startTitle(_ kind: PluginLiveMessageKind) -> String {
        switch kind {
        case .pubSub: String(localized: "Subscribe")
        case .topics: String(localized: "Start Following")
        case .notifications: String(localized: "Start Listening")
        @unknown default: String(localized: "Start Listening")
        }
    }

    static func channelsPrompt(_ kind: PluginLiveMessageKind) -> String {
        kind == .topics ? "orders, audit" : "order_events, audit"
    }

    static func sheetNote(_ kind: PluginLiveMessageKind) -> String {
        switch kind {
        case .pubSub:
            String(localized: "Separate names with commas. Patterns use glob syntax, such as news.*. A separate connection subscribes and closes with the tab.")
        case .topics:
            String(localized: "Separate names with commas. Reading starts at the end of each partition, without a consumer group, so no committed offset moves.")
        case .notifications:
            String(localized: "Separate names with commas. A separate session runs LISTEN and closes with the tab.")
        @unknown default:
            String(localized: "Separate names with commas.")
        }
    }

    static func publishTitle(_ kind: PluginLiveMessageKind) -> String {
        switch kind {
        case .pubSub: "PUBLISH"
        case .topics: String(localized: "Produce")
        case .notifications: "NOTIFY"
        @unknown default: String(localized: "Send")
        }
    }
}
