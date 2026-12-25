import Foundation
import TableProPluginKit

struct PrincipalStatementGenerator {
    struct EditorScript: Equatable {
        static let empty = EditorScript(text: "", hidesPasswords: false)

        let text: String
        let hidesPasswords: Bool
    }

    struct Review {
        static let empty = Review(steps: [], statements: [], editorScript: .empty, baseline: .empty)

        // What runs, in order. The only member that holds a typed password.
        var steps: [Step]
        let statements: [SchemaStatement]
        let editorScript: EditorScript
        let baseline: PrincipalBaseline
    }

    struct Step {
        let change: PrincipalChange
        let statements: [SchemaStatement]
    }

    static let passwordPlaceholder = "<password>"

    private let driver: any PluginPrincipalManagement

    init(driver: any PluginPrincipalManagement) {
        self.driver = driver
    }

    func generate(changes: [PrincipalChange]) throws -> [SchemaStatement] {
        try steps(changes: changes).flatMap(\.statements)
    }

    func steps(changes: [PrincipalChange]) throws -> [Step] {
        try Self.inExecutionOrder(changes).map { Step(change: $0, statements: try statements(for: $0)) }
    }

    func maskedStatements(changes: [PrincipalChange]) throws -> [SchemaStatement] {
        try generate(changes: changes.map { $0.maskingPassword(with: Self.passwordPlaceholder) })
    }

    func review(changes: [PrincipalChange], baseline: PrincipalBaseline) throws -> Review {
        Review(
            steps: try steps(changes: changes),
            statements: try maskedStatements(changes: changes),
            editorScript: try editorScript(changes: changes),
            // Read beside the statements, so the save finds out when what they were generated from moved.
            baseline: baseline.keepingRevokeBases(from: driver)
        )
    }

    func editorScript(changes: [PrincipalChange]) throws -> EditorScript {
        let masked = try maskedStatements(changes: changes).map(\.sql)
        let actual = try generate(changes: changes).map(\.sql)
        return EditorScript(
            text: masked
                .map { $0.hasSuffix(";") ? $0 : $0 + ";" }
                .joined(separator: "\n\n"),
            hidesPasswords: masked != actual
        )
    }

    private static func inExecutionOrder(_ changes: [PrincipalChange]) -> [PrincipalChange] {
        changes.sorted { $0.executionRank < $1.executionRank }
    }

    private func statements(for change: PrincipalChange) throws -> [SchemaStatement] {
        switch change {
        case let .create(definition):
            try wrap(
                driver.generateCreatePrincipalSQL(definition: definition),
                description: String(
                    format: String(localized: "Create %@"),
                    definition.ref.displayName
                ),
                isDestructive: false,
                carriesCredentials: !(definition.password ?? "").isEmpty
            )

        case let .alter(old, new):
            try wrap(
                driver.generateAlterPrincipalSQL(old: old, new: new),
                description: String(
                    format: String(localized: "Update %@"),
                    old.ref.displayName
                ),
                isDestructive: false,
                carriesCredentials: !(new.password ?? "").isEmpty
            )

        case let .setPassword(ref, password):
            try wrap(
                driver.generateSetPasswordSQL(principal: ref, password: password),
                description: String(
                    format: String(localized: "Change password for %@"),
                    ref.displayName
                ),
                isDestructive: false,
                carriesCredentials: true
            )

        case let .modifyGrants(changeSet):
            try grantStatements(changeSet)

        case let .drop(ref, options):
            try wrap(
                driver.generateDropPrincipalSQL(principal: ref, options: options),
                description: String(
                    format: String(localized: "Drop %@"),
                    ref.displayName
                ),
                isDestructive: true
            )
        }
    }

    private func grantStatements(_ changeSet: PluginPrincipalChangeSet) throws -> [SchemaStatement] {
        var statements: [SchemaStatement] = []

        if !changeSet.grantsToRemove.isEmpty {
            let revokes = driver.generateRevokeSQL(changeSet: changeSet)
            if revokes == nil, let reason = driver.revokeRefusal(changeSet: changeSet) {
                throw DatabaseError.queryFailed(reason)
            }
            statements += try wrap(
                revokes,
                description: String(
                    format: String(localized: "Revoke privileges from %@"),
                    changeSet.principal.displayName
                ),
                isDestructive: true
            )
        }
        if !changeSet.grantsToAdd.isEmpty {
            let grants = driver.generateGrantSQL(changeSet: changeSet)
            if grants == nil, let reason = driver.grantRefusal(changeSet: changeSet) {
                throw DatabaseError.queryFailed(reason)
            }
            statements += try wrap(
                grants,
                description: String(
                    format: String(localized: "Grant privileges to %@"),
                    changeSet.principal.displayName
                ),
                isDestructive: false
            )
        }
        return statements
    }

    private func wrap(
        _ sql: [String]?,
        description: String,
        isDestructive: Bool,
        carriesCredentials: Bool = false
    ) throws -> [SchemaStatement] {
        guard let sql else {
            throw DatabaseError.unsupportedOperation
        }
        return sql.map {
            SchemaStatement(
                sql: $0,
                description: description,
                isDestructive: isDestructive,
                carriesCredentials: carriesCredentials
            )
        }
    }
}
