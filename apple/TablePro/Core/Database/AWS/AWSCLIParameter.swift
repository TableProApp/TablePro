//
//  AWSCLIParameter.swift
//  TablePro
//

import Foundation

enum AWSCLIParameter {
    // The CLI sends a file's contents in place of file:// and fileb://, and version 1 a URL's response for http(s)://.
    private static let loadedPrefixes = ["file://", "fileb://", "http://", "https://"]

    // The CLI matches the prefix case-sensitively; any case is refused, since no valid value starts with one.
    static func isLoadedFromFileOrURL(_ value: String) -> Bool {
        let lowered = value.lowercased()
        return loadedPrefixes.contains { lowered.hasPrefix($0) }
    }
}
