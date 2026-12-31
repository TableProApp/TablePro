//
//  TransferDialogStorage.swift
//  TablePro
//

import Foundation

final class TransferDialogStorage: Sendable {
    static let shared = TransferDialogStorage()

    private let defaults: UserDefaults

    private enum Keys {
        static let lastExportFormatId = "com.TablePro.export.dialog.lastFormatId"
        static let lastResultsExportFormatId = "com.TablePro.export.dialog.lastResultsFormatId"
        static let lastImportEncoding = "com.TablePro.import.dialog.lastEncoding"
    }

    init(userDefaults: UserDefaults = AppStorageEnvironment.shared.defaults) {
        self.defaults = userDefaults
    }

    func loadLastExportFormatId(forResults: Bool = false) -> String? {
        defaults.string(forKey: forResults ? Keys.lastResultsExportFormatId : Keys.lastExportFormatId)
    }

    func saveLastExportFormatId(_ formatId: String, forResults: Bool = false) {
        defaults.set(formatId, forKey: forResults ? Keys.lastResultsExportFormatId : Keys.lastExportFormatId)
    }

    func loadLastImportEncoding() -> ImportEncoding {
        guard let rawValue = defaults.string(forKey: Keys.lastImportEncoding),
              let encoding = ImportEncoding(rawValue: rawValue) else {
            return .utf8
        }
        return encoding
    }

    func saveLastImportEncoding(_ encoding: ImportEncoding) {
        defaults.set(encoding.rawValue, forKey: Keys.lastImportEncoding)
    }
}
