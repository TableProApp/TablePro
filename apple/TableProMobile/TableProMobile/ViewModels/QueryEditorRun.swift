import Foundation
import Observation

// The editor's results and the run in flight belong to the connection, not the view: showing a table in the detail
// column and coming back finds them as they were, with Stop still reaching a running query.
@Observable
final class QueryEditorRun {
    let viewModel = QueryEditorViewModel()
    var appError: AppError?
    var isExecuting = false
    var executionTime: TimeInterval?
    var executeTask: Task<Void, Never>?
    var executionStartTime: Date?
}
