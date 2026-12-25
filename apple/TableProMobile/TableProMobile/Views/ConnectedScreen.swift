import Foundation

enum ConnectedScreen {
    case connecting
    case notConnected
    case failed(AppError)
    // A lost session keeps them too: what was read before the loss stays, under a banner that reconnects.
    case navigators

    static func resolve(phase: ConnectionCoordinator.ConnectionPhase, isHeldByEditor: Bool) -> ConnectedScreen {
        guard !isHeldByEditor else { return .navigators }
        switch phase {
        case .notConnected:
            return .notConnected
        case .connecting:
            return .connecting
        case .failed(let error):
            return .failed(error)
        case .connected, .lost:
            return .navigators
        }
    }

    // A connection just picked has no coordinator until its open starts.
    static func resolve(_ coordinator: ConnectionCoordinator?, isHeldByEditor: Bool) -> ConnectedScreen {
        guard let coordinator else { return .connecting }
        return resolve(phase: coordinator.phase, isHeldByEditor: isHeldByEditor)
    }

    var showsNavigators: Bool {
        if case .navigators = self { return true }
        return false
    }
}
