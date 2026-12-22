import Foundation
import TableProPluginKit

// The fields of an account the user changed, never a whole definition: a list read again replays only these over what
// the server holds now, so another admin's change to a field the user left alone stays.
struct PrincipalAlterDraft: Equatable {
    private(set) var canLogin: Bool?
    private(set) var attributes: [PluginPrincipalAttribute] = []
    private(set) var connectionLimit: Int??
    private(set) var comment: String??
    private(set) var addedRoles: [String] = []
    private(set) var removedRoles: [String] = []

    init(from original: PluginPrincipalDefinition, to edited: PluginPrincipalDefinition) {
        if edited.canLogin != original.canLogin {
            canLogin = edited.canLogin
        }
        attributes = edited.attributes.filter { attribute in
            original.attributes.first { $0.key == attribute.key }?.isEnabled != attribute.isEnabled
        }
        if edited.connectionLimit != original.connectionLimit {
            connectionLimit = .some(edited.connectionLimit)
        }
        if !CatalogName.same(edited.comment, original.comment) {
            comment = .some(edited.comment)
        }
        addedRoles = Self.names(edited.memberOf, missingFrom: original.memberOf)
        removedRoles = Self.names(original.memberOf, missingFrom: edited.memberOf)
    }

    var isEmpty: Bool {
        canLogin == nil && attributes.isEmpty && connectionLimit == nil && comment == nil
            && addedRoles.isEmpty && removedRoles.isEmpty
    }

    func applied(to original: PluginPrincipalDefinition) -> PluginPrincipalDefinition {
        var attributes = original.attributes.map { attribute in
            self.attributes.first { $0.key == attribute.key } ?? attribute
        }
        attributes += self.attributes.filter { changed in !original.attributes.contains { $0.key == changed.key } }
        let kept = original.memberOf.filter { role in !removedRoles.contains { CatalogName.same($0, role) } }
        return PluginPrincipalDefinition(
            ref: original.ref,
            password: nil,
            canLogin: canLogin ?? original.canLogin,
            attributes: attributes,
            memberOf: kept + Self.names(addedRoles, missingFrom: kept),
            connectionLimit: connectionLimit ?? original.connectionLimit,
            comment: comment ?? original.comment
        )
    }

    private static func names(_ names: [String], missingFrom others: [String]) -> [String] {
        names.filter { name in !others.contains { CatalogName.same($0, name) } }
    }
}
