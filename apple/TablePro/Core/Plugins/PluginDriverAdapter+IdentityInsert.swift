//
//  PluginDriverAdapter+IdentityInsert.swift
//  TablePro
//

import Foundation

// The table this session holds IDENTITY_INSERT for, so an app write that moves it can put it back.
extension PluginDriverAdapter {
    private var tracksIdentityInsert: Bool {
        ExplicitIdentityInsert.style(for: connection.type) == .identityInsertSession
    }

    // Once the server answered: a switch it refused changes nothing it holds. A failed text that named the setting
    // may have run part of itself, so the setting is then unknown.
    func noteIdentityInsert<T>(after texts: [String], _ run: () async throws -> T) async throws -> T {
        guard tracksIdentityInsert, texts.contains(where: ExplicitIdentityInsert.mentions) else { return try await run() }
        do {
            let result = try await run()
            noteIdentityInsert(texts)
            return result
        } catch {
            updateIdentityInsertHolder { _ in .unknown }
            throw error
        }
    }

    func noteIdentityInsert(_ texts: [String]) {
        guard tracksIdentityInsert else { return }
        let bareNamesMove = PluginMetadataRegistry.shared.snapshot(for: connection.type)?
            .capabilities.schemaSwitchScopesUnqualifiedNames ?? false
        let schema = currentSchema
        updateIdentityInsertHolder {
            ExplicitIdentityInsert.holder(after: texts, from: $0, bareNamesMove: bareNamesMove, bareNamesIn: schema)
        }
    }

    func noteIdentityInsertUnknown(after text: String) {
        guard tracksIdentityInsert, ExplicitIdentityInsert.mentions(text) else { return }
        updateIdentityInsertHolder { _ in .unknown }
    }
}
