//
//  ConnectingStateView.swift
//  TablePro
//

import AppKit
import SwiftUI
import TableProPluginKit

// Not ContentUnavailableView, which Apple documents for settled states. Mounted early so the first stages are heard, shown after LoadingRevealPolicy.grace.
internal struct ConnectingStateView: View {
    internal let connection: DatabaseConnection
    internal let onCancel: () -> Void

    @StateObject private var observer: ConnectionStageObserver
    @State private var showsCard = false

    // Keeps its height when empty, so the bar and Cancel never move as steps come and go.
    @ScaledMetric(relativeTo: .callout) private var descriptionHeight: CGFloat = 16

    internal init(connection: DatabaseConnection, onCancel: @escaping () -> Void) {
        self.connection = connection
        self.onCancel = onCancel
        _observer = StateObject(wrappedValue: ConnectionStageObserver(connectionId: connection.id))
    }

    internal var body: some View {
        Group {
            if showsCard {
                card
            } else {
                // A full-size clear color, not nothing: LoadingReveal as the pane's root left no view for the frame and task to attach to.
                Color.clear
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .loadingRevealGate(isActive: true, isRevealed: $showsCard)
        // Out here so a step that lands before the card shows is still spoken.
        .onChange(of: observer.stage) { newStage in
            guard let newStage else { return }
            announce(newStage)
        }
    }

    private var card: some View {
        VStack(spacing: 18) {
            ConnectionTypeIcon(type: connection.type, iconName: connection.iconName, pulses: true)
                .font(.largeTitle)
                .imageScale(.large)
                .foregroundStyle(.secondary)
                .frame(height: 44)

            VStack(spacing: 6) {
                Text(String(format: String(localized: "Connecting to %@"), connection.name))
                    .font(.title2)
                    .fontWeight(.semibold)
                    .lineLimit(1)
                    .truncationMode(.middle)
                ConnectionEndpointLabel(connection: connection)
            }

            progressLine

            Button(role: .cancel, action: onCancel) {
                Text(String(localized: "Cancel"))
                    .frame(minWidth: 80)
            }
            .secondaryActionStyle()
            .heroControlSize()
            .keyboardShortcut(.cancelAction)
            .accessibilityIdentifier("connection-connecting-cancel")
        }
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(accessibilityStatus)
        .accessibilityIdentifier("connection-connecting")
    }

    // A bar with the description above it, as Finder's Connect to Server does; the HIG rules out labeling a spinner.
    @ViewBuilder
    private var progressLine: some View {
        VStack(spacing: 6) {
            Text(stepDescription ?? "")
                .font(.callout)
                .foregroundStyle(.secondary)
                .lineLimit(1)
                .truncationMode(.middle)
                .frame(height: descriptionHeight)

            ProgressView()
                .progressViewStyle(.linear)

            if observer.isTakingLonger {
                Text(String(localized: "This is taking longer than usual."))
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
        }
        .frame(maxWidth: 420)
        .multilineTextAlignment(.center)
    }

    private var stepDescription: String? {
        guard let stage = observer.stage else { return nil }
        return ConnectionStageLabelFormatter.description(for: stage, connection: connection)
    }

    private var accessibilityStatus: String {
        guard let stage = observer.stage else {
            return String(format: String(localized: "Connecting to %@"), connection.name)
        }
        return ConnectionStageLabelFormatter.announcement(for: stage, connection: connection)
    }

    // Posted per step: updatesFrequently is a polling hint, wrong for a few discrete steps.
    private func announce(_ stage: ConnectionStage) {
        AccessibilityAnnouncement.post(
            ConnectionStageLabelFormatter.announcement(for: stage, connection: connection)
        )
    }
}
