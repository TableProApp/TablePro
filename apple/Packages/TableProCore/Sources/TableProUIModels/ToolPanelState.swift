import Foundation

// One panel of a server tool: what it shows decides whether Retry is offered and whether older rows stay on screen.
public enum ToolPanelState: Equatable, Sendable {
    case loading
    case empty
    case failed(message: String)
    // A read failed after an earlier one landed: the rows it already showed stay, with the failure beside them.
    case loaded(staleFailure: String?)

    // Rows on hand always show, whatever brought them: a panel never covers rows with a spinner or an error.
    public static func resolve(hasLoaded: Bool, isEmpty: Bool, failure: String?) -> ToolPanelState {
        if let failure, !failure.isEmpty {
            return isEmpty ? .failed(message: failure) : .loaded(staleFailure: failure)
        }
        guard hasLoaded || !isEmpty else { return .loading }
        return isEmpty ? .empty : .loaded(staleFailure: nil)
    }

    public var offersRetry: Bool {
        switch self {
        case .failed: true
        case .loaded(let staleFailure): staleFailure != nil
        case .loading, .empty: false
        }
    }
}
