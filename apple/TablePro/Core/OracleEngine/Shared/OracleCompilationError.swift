import Foundation
import TableProFFI

nonisolated struct OracleCompilationError: Sendable, Equatable {
    let line: Int
    let column: Int
    let text: String

    // The core writes a compile error as `line:column text`.
    init?(notice: String) {
        guard let space = notice.firstIndex(of: " ") else { return nil }
        let position = notice[..<space].split(separator: ":")
        guard position.count == 2, let line = Int(position[0]), let column = Int(position[1]) else { return nil }
        self.line = line
        self.column = column
        text = notice[space...].trimmingCharacters(in: .whitespacesAndNewlines)
    }

    static func message(for errors: [OracleCompilationError], unit: CompiledUnit?) -> String {
        let header = unit.map {
            String(format: String(localized: "%1$@ %2$@ was created with compilation errors:"), $0.kind, $0.name)
        }
        let lines = errors.map { error in
            String(
                format: String(localized: "Line %1$lld, column %2$lld: %3$@"),
                Int64(error.line), Int64(error.column), error.text
            )
        }
        return ([header].compactMap { $0 } + lines).joined(separator: "\n")
    }
}
