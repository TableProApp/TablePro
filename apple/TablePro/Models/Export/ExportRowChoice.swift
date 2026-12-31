import Foundation

// One line of the export sheet's Rows choice.
internal struct ExportRowChoice: Identifiable {
    internal let id: String
    internal let title: String
    // Nil when the count isn't known exactly.
    internal let rowCount: Int?
    internal var notice: String?
    internal var noticeSeverity: NoticeSeverity = .warning
}

internal extension ExportMode {
    var rowChoices: [ExportRowChoice] {
        switch self {
        case .tables: []
        case .queryResult(let request): request.scopes.map(\.choice)
        case .dataSource(let request):
            request.scopes.map { ExportRowChoice(id: $0.id, title: $0.title, rowCount: $0.rowCount) }
        }
    }

    var initialRowChoiceId: String? {
        switch self {
        case .tables: nil
        case .queryResult(let request): request.initialScopeId
        case .dataSource(let request): request.initialScope?.id
        }
    }

    var resultTitle: String? {
        switch self {
        case .tables: nil
        case .queryResult(let request): request.title
        case .dataSource(let request): request.title
        }
    }
}
