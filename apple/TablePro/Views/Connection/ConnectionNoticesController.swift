//
//  ConnectionNoticesController.swift
//  TablePro
//

import AppKit
import Combine
import SwiftUI

// The connection the window shows, so its notices follow a switch without rebuilding the host.
@MainActor
internal final class ConnectionNoticeTarget: ObservableObject {
    @Published var connectionId: UUID?
}

// Notices about the whole connection: the reconnect while it redials and each open transaction. They sit at the top of
// the content column, in its split item accessory, where AppKit draws the scroll edge (HIG Windows: no critical status
// in a bottom bar).
internal struct ConnectionNoticesView: View {
    @ObservedObject var target: ConnectionNoticeTarget
    @ObservedObject var databaseManager: DatabaseManager
    let onCancelRecovery: @MainActor (UUID) -> Void
    let onHeightChange: (CGFloat) -> Void

    var body: some View {
        VStack(spacing: 0) {
            if let connectionId = target.connectionId, let session = databaseManager.session(for: connectionId) {
                if let recovery = session.recovery {
                    ConnectionRecoveryNotice(
                        content: ConnectionRecoveryBarContent(connectionName: session.connection.name, progress: recovery)
                    ) {
                        onCancelRecovery(connectionId)
                    }
                }
                ConnectionTransactionNotices(
                    connectionId: connectionId,
                    transactions: databaseManager.sessionTransactions,
                    databaseManager: databaseManager
                )
            }
        }
        .frame(maxWidth: .infinity)
        .fixedSize(horizontal: false, vertical: true)
        .onGeometryChange(for: CGFloat.self) { proxy in
            proxy.size.height
        } action: { height in
            onHeightChange(height)
        }
    }
}

// Hosts the notices with no sizing of its own, so the split item's width never follows them; the height is the
// notices' own. Whether there is anything to show is read from the models, since a hidden accessory may not lay out.
@MainActor
internal final class ConnectionNoticesController: NSViewController {
    let target = ConnectionNoticeTarget()
    var onCancelRecovery: (UUID) -> Void = { _ in }
    var onVisibilityChange: (Bool) -> Void = { _ in }
    private var heightConstraint: NSLayoutConstraint?
    private var observation: AnyCancellable?

    static func hasNotices(for connectionId: UUID?, in manager: DatabaseManager = .shared) -> Bool {
        guard let connectionId, let session = manager.session(for: connectionId) else { return false }
        return session.recovery != nil || !manager.sessionTransactions.holds(for: connectionId).isEmpty
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        let manager = DatabaseManager.shared
        observation = manager.objectWillChange
            .merge(with: manager.sessionTransactions.objectWillChange, target.objectWillChange)
            .receive(on: RunLoop.main)
            .sink { [weak self] _ in self?.refreshVisibility() }
    }

    func refreshVisibility() {
        onVisibilityChange(Self.hasNotices(for: target.connectionId))
    }

    override func loadView() {
        let host = NSHostingView(rootView: ConnectionNoticesView(
            target: target,
            databaseManager: .shared,
            onCancelRecovery: { [weak self] in self?.onCancelRecovery($0) },
            onHeightChange: { [weak self] in self?.apply(height: $0) }
        ))
        host.sizingOptions = []
        let height = host.heightAnchor.constraint(equalToConstant: 0)
        height.isActive = true
        heightConstraint = height
        view = host
    }

    private func apply(height: CGFloat) {
        guard let heightConstraint, heightConstraint.constant != height else { return }
        heightConstraint.constant = height
    }
}
