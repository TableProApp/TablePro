//
//  ConnectionWindowPaneResolverTests.swift
//  TableProTests
//
//  The failed-connect window used to keep painting a stale "Connecting" pane,
//  and the one rebuild path that could have replaced it resolved to an empty
//  pane instead. Both dead ends are unreachable through this resolver.
//

import Foundation
@testable import TablePro
import Testing

struct ConnectionWindowPaneResolverTests {
    private static let failure = ConnectionFailureInfo(message: "Could not connect to the server.")

    private static let everyUnavailableReason: [ConnectionUnavailableReason] = [
        .notConnected,
        .cancelled,
        .disconnected(nil),
        .disconnectedByUser,
        .failed(failure),
        .actionRequired(failure, .installPlugin)
    ]

    private static let everyPane: [ConnectionWindowPane] =
        [.content, .connecting, .empty] + everyUnavailableReason.map { .unavailable($0) }

    @Test("A failed connection shows its own pane, never a spinner and never a blank window")
    func failureResolvesToUnavailablePane() {
        let pane = ConnectionWindowPaneResolver.pane(
            phase: .unavailable(.failed(Self.failure)),
            hasConnection: true,
            hasRenderableSession: false
        )

        #expect(pane == .unavailable(.failed(Self.failure)))
        #expect(pane != .connecting)
        #expect(pane != .empty)
    }

    /// The pane used to decide whether the window had a sidebar and an inspector at all, which is
    /// what made a connect slower than half a second rebuild the window twice. It answers for the
    /// detail pane's content and for nothing else now; the only thing left reading it is the strip,
    /// through this one property.
    @Test("Only content counts as content")
    func onlyContentHasContent() {
        #expect(ConnectionWindowPane.content.hasContent)
        #expect(!ConnectionWindowPane.connecting.hasContent)
        #expect(!ConnectionWindowPane.empty.hasContent)

        for reason in Self.everyUnavailableReason {
            #expect(!ConnectionWindowPane.unavailable(reason).hasContent)
        }
    }

    @Test("A lone workspace never earns a strip")
    func loneWorkspaceHasNoStrip() {
        #expect(!ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: true, workspaceCount: 1, isClosing: false))
        #expect(!ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: true, workspaceCount: 0, isClosing: false))
    }

    @Test("The setting shows the strip once a second workspace exists")
    func settingGovernsTheStripFromTwoWorkspaces() {
        #expect(ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: true, workspaceCount: 2, isClosing: false))
        #expect(!ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: false, workspaceCount: 2, isClosing: false))
    }

    // Closing cannot be read off the pane: a closing window and a workspace with no connection resolve to the same one.
    @Test("A closing window is given no strip")
    func closingWindowNeverGainsAStrip() {
        #expect(!ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: true, workspaceCount: 2, isClosing: true))
        #expect(!ConnectionWindowPaneResolver.showsWorkspaceRail(preferenceEnabled: false, workspaceCount: 2, isClosing: true))
    }

    // MARK: - Dialling

    /// There is no timer in here any more. A connect reports itself from the moment it starts, and
    /// the wait that decides whether a card is ever drawn lives in the view, where it changes what
    /// is revealed rather than what the window is built from.
    @Test("A connect resolves to its own pane from the first frame")
    func connectingResolvesImmediately() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .connecting,
            hasConnection: true,
            hasRenderableSession: false
        ) == .connecting)
    }

    /// `.idle` answers for a window that has finished dialling and for one that has not begun, and
    /// only the caller knows which. `awaitsAutoConnect` is that answer, known when the workspace is
    /// built, so the window says it is coming up instead of reporting a failure that has not
    /// happened and then correcting itself half a second later.
    @Test("A window about to dial is not a window that failed to")
    func idleAwaitingAutoConnectIsConnecting() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .idle,
            hasConnection: true,
            hasRenderableSession: false,
            awaitsAutoConnect: true
        ) == .connecting)
    }

    @Test("A window the user has to connect by hand says so at once")
    func idleWithoutAutoConnectOffersToConnect() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .idle,
            hasConnection: true,
            hasRenderableSession: false,
            awaitsAutoConnect: false
        ) == .unavailable(.notConnected))
    }

    /// A session that is already up outranks the intent to dial, so a window adopting one never
    /// shows a connecting card over content it already has.
    @Test("A renderable session outranks the intent to dial")
    func renderableSessionWinsOverAutoConnect() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .idle,
            hasConnection: true,
            hasRenderableSession: true,
            awaitsAutoConnect: true
        ) == .content)
    }

    /// A window with no connection record has nothing to dial, so the intent cannot turn an empty
    /// window into one that looks like it is working.
    @Test("Connecting needs a connection to be connecting to")
    func noConnectionStaysEmpty() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .connecting,
            hasConnection: false,
            hasRenderableSession: false
        ) == .empty)

        #expect(ConnectionWindowPaneResolver.pane(
            phase: .idle,
            hasConnection: false,
            hasRenderableSession: false,
            awaitsAutoConnect: true
        ) == .empty)
    }

    /// A server that refuses in 20ms is an answer, not a wait, and the intent to dial cannot hold
    /// a settled phase back.
    @Test("A settled phase ignores the intent to dial")
    func settledPhasesIgnoreTheIntentToDial() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .unavailable(.failed(Self.failure)),
            hasConnection: true,
            hasRenderableSession: false,
            awaitsAutoConnect: true
        ) == .unavailable(.failed(Self.failure)))

        #expect(ConnectionWindowPaneResolver.pane(
            phase: .connected,
            hasConnection: true,
            hasRenderableSession: true,
            awaitsAutoConnect: true
        ) == .content)

        #expect(ConnectionWindowPaneResolver.pane(
            phase: .closing,
            hasConnection: true,
            hasRenderableSession: true,
            awaitsAutoConnect: true
        ) == .empty)
    }

    @Test("Every unavailable reason reaches its pane")
    func everyUnavailableReasonResolves() {
        let reasons: [ConnectionUnavailableReason] = [
            .cancelled,
            .disconnected(nil),
            .failed(Self.failure),
            .actionRequired(Self.failure, .installPlugin)
        ]

        for reason in reasons {
            let pane = ConnectionWindowPaneResolver.pane(
                phase: .unavailable(reason),
                hasConnection: true,
                hasRenderableSession: false
            )

            #expect(pane == .unavailable(reason))
        }
    }

    @Test("Connecting shows the spinner only while a connection is known")
    func connectingNeedsAConnection() {
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .connecting, hasConnection: true, hasRenderableSession: false
            ) == .connecting
        )
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .connecting, hasConnection: false, hasRenderableSession: false
            ) == .empty
        )
    }

    @Test("Connected content needs a renderable session")
    func connectedNeedsRenderableSession() {
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .connected, hasConnection: true, hasRenderableSession: true
            ) == .content
        )
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .connected, hasConnection: true, hasRenderableSession: false
            ) == .empty
        )
    }

    @Test("A restored window that has not connected yet offers to connect")
    func idleWithConnectionOffersToConnect() {
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .idle, hasConnection: true, hasRenderableSession: false
            ) == .unavailable(.notConnected)
        )
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .idle, hasConnection: false, hasRenderableSession: false
            ) == .empty
        )
        #expect(
            ConnectionWindowPaneResolver.pane(
                phase: .idle, hasConnection: true, hasRenderableSession: true
            ) == .content
        )
    }

    @Test("A closing window renders nothing whatever its session looks like")
    func closingIsAlwaysEmpty() {
        for hasConnection in [true, false] {
            for hasRenderableSession in [true, false] {
                let pane = ConnectionWindowPaneResolver.pane(
                    phase: .closing,
                    hasConnection: hasConnection,
                    hasRenderableSession: hasRenderableSession
                )

                #expect(pane == .empty)
            }
        }
    }

    /// `.idle` is left out on purpose: it is the one phase that can resolve to a card, and only
    /// for a window whose intent to dial is already recorded. Its own rules are above.
    @Test("No combination of inputs shows a spinner for a phase that is not connecting")
    func spinnerOnlyForConnecting() {
        let phases: [ConnectionWindowPhase] = [
            .connected,
            .closing,
            .unavailable(.cancelled),
            .unavailable(.disconnected(nil)),
            .unavailable(.failed(Self.failure)),
            .unavailable(.actionRequired(Self.failure, .installPlugin))
        ]

        for phase in phases {
            for hasConnection in [true, false] {
                for hasRenderableSession in [true, false] {
                    for awaitsAutoConnect in [true, false] {
                        let pane = ConnectionWindowPaneResolver.pane(
                            phase: phase,
                            hasConnection: hasConnection,
                            hasRenderableSession: hasRenderableSession,
                            awaitsAutoConnect: awaitsAutoConnect
                        )

                        #expect(pane != .connecting, "\(phase) must never resolve to a spinner")
                    }
                }
            }
        }
    }

    @Test("The tab strip shows over content while the tab bar setting is on")
    func tabStripShowsOverContent() {
        #expect(ConnectionWindowPaneResolver.showsTabStrip(preferenceEnabled: true, pane: .content, contentMode: .browse))
    }

    @Test("Hide Tab Bar takes the strip off content")
    func hiddenTabBarHidesTheStrip() {
        #expect(!ConnectionWindowPaneResolver.showsTabStrip(preferenceEnabled: false, pane: .content, contentMode: .browse))
    }

    @Test("A pane with no session behind it shows no tab strip, whatever the setting")
    func tabStripBandHiddenWithoutContent() {
        for pane in [
            ConnectionWindowPane.connecting,
            .unavailable(.notConnected),
            .unavailable(.failed(Self.failure)),
            .empty,
        ] {
            for preferenceEnabled in [true, false] {
                #expect(
                    !ConnectionWindowPaneResolver.showsTabStrip(
                        preferenceEnabled: preferenceEnabled,
                        pane: pane,
                        contentMode: .browse
                    ),
                    "\(pane)"
                )
            }
        }
    }

    // The conversation replaces the browse content the tabs belong to.
    @Test("Agent mode shows no tab strip, whatever the pane or the setting")
    func tabStripBandHiddenInAgentMode() {
        for pane in Self.everyPane {
            for preferenceEnabled in [true, false] {
                #expect(
                    !ConnectionWindowPaneResolver.showsTabStrip(
                        preferenceEnabled: preferenceEnabled,
                        pane: pane,
                        contentMode: .agent
                    ),
                    "\(pane), setting \(preferenceEnabled)"
                )
            }
        }
    }

    @Test("Browsing always draws the browse tree in the detail column")
    func browsingDrawsTheBrowseTree() {
        for pane in Self.everyPane {
            #expect(ConnectionWindowPaneResolver.detailMode(for: pane, contentMode: .browse) == .browse, "\(pane)")
        }
    }

    /// The conversation is drawn while connecting on purpose: the prompt the user typed is what
    /// they are waiting with.
    @Test("Agent mode draws the conversation over a connection that is up or coming up")
    func agentModeDrawsTheConversation() {
        #expect(ConnectionWindowPaneResolver.detailMode(for: .content, contentMode: .agent) == .agent)
        #expect(ConnectionWindowPaneResolver.detailMode(for: .connecting, contentMode: .agent) == .agent)
    }

    /// The error, Retry, sign-in and Manage Connections live on the browse side's unavailable
    /// screen, and a composer with none of them is a dead end.
    @Test("Agent mode hands the detail column back over a connection that cannot be reached")
    func agentModeYieldsToTheUnavailableScreen() {
        let panes: [ConnectionWindowPane] = [.empty] + Self.everyUnavailableReason.map { .unavailable($0) }
        for pane in panes {
            #expect(ConnectionWindowPaneResolver.detailMode(for: pane, contentMode: .agent) == .browse, "\(pane)")
        }
    }
}
