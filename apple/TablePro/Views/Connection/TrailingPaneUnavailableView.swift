//
//  TrailingPaneUnavailableView.swift
//  TablePro
//

import SwiftUI

internal struct TrailingPaneUnavailableView: View {
    internal enum Reason: Equatable {
        case connecting
        case notConnected

        // The detail pane's own state, so the inspector never says Not Connected while it dials.
        internal static func forPane(_ pane: ConnectionWindowPane) -> Reason {
            pane == .connecting ? .connecting : .notConnected
        }
    }

    private let surface: TrailingPaneSurface
    private let reason: Reason
    private let paneState: TrailingPaneState?
    private let onConnect: (() -> Void)?

    internal init(
        surface: TrailingPaneSurface,
        reason: Reason,
        paneState: TrailingPaneState?,
        onConnect: (() -> Void)? = nil
    ) {
        self.surface = surface
        self.reason = reason
        self.paneState = paneState
        self.onConnect = onConnect
    }

    internal var body: some View {
        VStack(spacing: 0) {
            TrailingPaneHeaderView(
                surface: surface,
                paneState: paneState,
                hasContent: false
            ) { _ in
                EmptyView()
            }
            if reason == .connecting {
                UnavailableStateView {
                    Label {
                        Text(title)
                    } icon: {
                        ProgressView()
                            .controlSize(.small)
                    }
                } description: {
                    Text(description)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                // The window's own reconnect, so the pane offers its next step (design.md: every unavailable state).
                UnavailableStateView {
                    Label(title, systemImage: systemImage)
                } description: {
                    Text(description)
                } actions: {
                    if let onConnect {
                        Button(String(localized: "Connect"), action: onConnect)
                            .secondaryActionStyle()
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
    }

    private var title: String {
        switch reason {
        case .connecting: String(localized: "Connecting")
        case .notConnected: String(localized: "Not Connected")
        }
    }

    // Neutral on purpose: the detail pane names why it has no content. `cable.connector.slash` is macOS 14.
    private var systemImage: String {
        "bolt.horizontal.circle"
    }

    private var description: String {
        switch surface {
        case .inspector:
            String(localized: "Row fields appear once the connection is up")
        case .assistant:
            String(localized: "The assistant answers once the connection is up")
        }
    }
}
