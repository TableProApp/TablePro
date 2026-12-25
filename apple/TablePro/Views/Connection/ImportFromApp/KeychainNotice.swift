//
//  KeychainNotice.swift
//  TablePro
//

import Foundation

struct KeychainNotice: Equatable {
    let appName: String
    let promptCount: Int

    static func needed(
        for importer: any ForeignAppImporter,
        request: ForeignImportRequest,
        inventory: ForeignAppInventory
    ) -> KeychainNotice? {
        guard request.includePasswords, importer.readsPasswordsFromKeychain, inventory.keychainPrompts > 0 else {
            return nil
        }
        return KeychainNotice(appName: importer.displayName, promptCount: inventory.keychainPrompts)
    }

    // Under Include Passwords, before the import starts, so no notice sheet opens over it.
    var footnote: String {
        String(
            format: String(localized: "macOS asks for your login password up to %1$lld times, once for each password %2$@ saved. Click Always Allow on each prompt."),
            promptCount,
            appName
        )
    }
}
