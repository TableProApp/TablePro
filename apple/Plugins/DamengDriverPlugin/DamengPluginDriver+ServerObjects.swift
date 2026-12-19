import Foundation
import TableProDamengCore
import TableProPluginKit

enum DamengServerObjects {
    static let packageKindId = "package"
    static let synonymKindId = "synonym"

    static var kinds: [PluginServerObjectKind] {
        [
            PluginServerObjectKind(
                id: packageKindId,
                displayName: String(localized: "Package"),
                pluralDisplayName: String(localized: "Packages"),
                iconName: "shippingbox",
                scope: .container
            ),
            PluginServerObjectKind(
                id: synonymKindId,
                displayName: String(localized: "Synonym"),
                pluralDisplayName: String(localized: "Synonyms"),
                iconName: "link",
                scope: .container
            )
        ]
    }
}

extension DamengPluginDriver {
    var serverObjectKinds: [PluginServerObjectKind] { DamengServerObjects.kinds }

    func fetchServerObjects(ofKind kindId: String, schema: String?) async throws -> [PluginServerObjectInfo] {
        let owner = effectiveSchema(schema)
        switch kindId {
        case DamengServerObjects.packageKindId:
            return try await packages(schema: owner, name: nil)
        case DamengServerObjects.synonymKindId:
            return try await synonyms(schema: owner, name: nil).map { synonymObject($0, owner: owner, definition: nil) }
        default:
            return []
        }
    }

    // The tab reads the object again, so it shows what an ALTER or a recompile left.
    func fetchServerObject(_ object: PluginServerObjectInfo) async throws -> PluginServerObjectInfo {
        let owner = effectiveSchema(object.schema)
        switch object.kindId {
        case DamengServerObjects.packageKindId:
            guard let listed = try await packages(schema: owner, name: object.name).first else {
                throw PluginObjectSourceError.notFound(object.name)
            }
            let source = try await catalogRows(DamengCatalogQueries.packageSource(schema: owner, name: object.name))
            guard let definition = DamengCatalogQueries.packageDefinition(source) else {
                throw PluginObjectSourceError.insufficientPrivilege(object.name)
            }
            return PluginServerObjectInfo(
                kindId: listed.kindId,
                name: listed.name,
                schema: listed.schema,
                identity: object.identity,
                detail: listed.detail,
                definition: definition,
                attributes: listed.attributes
            )
        case DamengServerObjects.synonymKindId:
            guard let synonym = try await synonyms(schema: owner, name: object.name).first else {
                throw PluginObjectSourceError.notFound(object.name)
            }
            let definition = DamengCatalogQueries.synonymDefinition(synonym, quote: quoteIdentifier)
            return synonymObject(synonym, owner: owner, definition: definition)
        default:
            throw PluginObjectSourceError.unsupported(object.name)
        }
    }

    // ALL_OBJECTS lists a package's specification and body as two objects of one name.
    private func packages(schema: String, name: String?) async throws -> [PluginServerObjectInfo] {
        let query = DamengCatalogQueries.objects(schema: schema, types: ["PACKAGE", "PACKAGE BODY"], name: name)
        let objects = try await catalogRows(query).compactMap(DamengCatalogQueries.objectRow)
        var order: [String] = []
        var statuses: [String: (specification: String?, body: String?)] = [:]
        for object in objects {
            if statuses[object.name] == nil {
                order.append(object.name)
                statuses[object.name] = (nil, nil)
            }
            if object.type.uppercased() == "PACKAGE BODY" {
                statuses[object.name]?.body = object.status ?? ""
            } else {
                statuses[object.name]?.specification = object.status ?? ""
            }
        }
        return order.compactMap { packageName -> PluginServerObjectInfo? in
            guard let status = statuses[packageName], status.specification != nil else { return nil }
            var attributes: [PluginObjectAttribute] = []
            if let specification = status.specification, !specification.isEmpty {
                attributes.append(PluginObjectAttribute(label: "Status", value: specification))
            }
            if let body = status.body, !body.isEmpty {
                attributes.append(PluginObjectAttribute(label: "Body Status", value: body))
            }
            return PluginServerObjectInfo(
                kindId: DamengServerObjects.packageKindId,
                name: packageName,
                schema: schema,
                identity: packageName,
                attributes: attributes
            )
        }
    }

    private func synonyms(schema: String, name: String?) async throws -> [DamengSynonymRow] {
        try await catalogRows(DamengCatalogQueries.synonyms(schema: schema, name: name))
            .compactMap(DamengCatalogQueries.synonymRow)
    }

    private func synonymObject(_ synonym: DamengSynonymRow, owner: String, definition: String?) -> PluginServerObjectInfo {
        var target = [synonym.targetSchema, synonym.targetName].compactMap { $0 }.joined(separator: ".")
        if let link = synonym.dbLink {
            target += "@\(link)"
        }
        return PluginServerObjectInfo(
            kindId: DamengServerObjects.synonymKindId,
            name: synonym.name,
            schema: synonym.schema ?? owner,
            identity: synonym.name,
            detail: target,
            definition: definition,
            attributes: [PluginObjectAttribute(label: "Target", value: target)]
        )
    }
}
