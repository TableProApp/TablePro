import Foundation

nonisolated struct OracleServerRelease: Sendable, Equatable {
    let major: Int
    // The second field of `23.4.0.24.05`.
    let update: Int

    init(major: Int, update: Int = 0) {
        self.major = major
        self.update = update
    }

    init?(version: String?) {
        let fields = (version ?? "").split(separator: ".").map { Int($0) }
        guard let first = fields.first, let major = first else { return nil }
        self.init(major: major, update: fields.count > 1 ? fields[1] ?? 0 : 0)
    }

    // 12.1 brought identity and invisible columns.
    var hasIdentityColumns: Bool { major >= 12 }

    // 12.1 brought pluggable databases.
    var hasContainers: Bool { major >= 12 }

    // 12.1 brought `OFFSET n ROWS` and `FETCH FIRST n ROWS ONLY`. 11g answers ORA-00933.
    var hasRowLimitingClause: Bool { major >= 12 }

    // 23ai runs a SELECT with no FROM.
    var selectsWithoutFrom: Bool { major >= 23 }
}
