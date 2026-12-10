//
//  AWSCLIParameter.swift
//  TablePro
//

import Foundation

enum AWSCLIParameter {
    // The CLI sends a file's contents in place of file:// and fileb://, and version 1 a URL's response for http(s)://.
    private static let loadedPrefixes: [[UInt8]] = ["file://", "fileb://", "http://", "https://"].map { Array($0.utf8) }

    // Bytes, as the CLI compares code points: String.hasPrefix misses "http://" followed by a combining mark.
    static func isLoadedFromFileOrURL(_ value: String) -> Bool {
        let head = value.utf8.prefix(8).map { (0x41...0x5A).contains($0) ? $0 | 0x20 : $0 }
        return loadedPrefixes.contains { head.starts(with: $0) }
    }
}
