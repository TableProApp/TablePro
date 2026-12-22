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

    @Test("A connect resolves to its own pane from the first frame")
    func connectingResolvesImmediately() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .connecting,
            hasConnection: true,
            hasRenderableSession: false
        ) == .connecting)
    }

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

    @Test("A renderable session outranks the intent to dial")
    func renderableSessionWinsOverAutoConnect() {
        #expect(ConnectionWindowPaneResolver.pane(
            phase: .idle,
            hasConnection: true,
            hasRenderableSession: true,
            awaitsAutoConnect: true
        ) == .content)
    }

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

    @Test("One tab on content shows no tab bar, as the system's window tab bar does")
    func oneTabHidesTheBar() {
        for count in [0, 1] {
            #expect(!ConnectionWindowPaneResolver.showsTabStrip(alwaysShow: false, tabCount: count, pane: .content))
        }
    }

    @Test("A second tab shows the tab bar")
    func twoTabsShowTheBar() {
        for count in [2, 3, 12] {
            #expect(ConnectionWindowPaneResolver.showsTabStrip(alwaysShow: false, tabCount: count, pane: .content))
        }
    }

    @Test("Always Show Tab Bar keeps the bar over a single tab")
    func alwaysShowKeepsTheBar() {
        for count in [0, 1, 2] {
            #expect(ConnectionWindowPaneResolver.showsTabStrip(alwaysShow: true, tabCount: count, pane: .content))
        }
    }

    @Test("A pane with no session behind it shows no tab strip, whatever the setting and count")
    func tabStripBandHiddenWithoutContent() {
        for pane in [
            ConnectionWindowPane.connecting,
            .unavailable(.notConnected),
            .unavailable(.failed(Self.failure)),
            .empty,
        ] {
            for alwaysShow in [true, false] {
                for count in [1, 2] {
                    #expect(
                        !ConnectionWindowPaneResolver.showsTabStrip(alwaysShow: alwaysShow, tabCount: count, pane: pane),
                        "\(pane)"
                    )
                }
            }
        }
    }
}
