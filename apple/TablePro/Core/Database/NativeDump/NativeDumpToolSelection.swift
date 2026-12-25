//
//  NativeDumpToolSelection.swift
//  TablePro
//

import Foundation

/// Which binary a tool-driven dump or restore should run, once the server it talks to is known.
///
/// `incompatible` is not `missing`: the tool is installed and cannot reach this server, so the
/// message names the version to install rather than the package that provides the command.
enum NativeDumpToolSelection: Equatable, Sendable {
    // `versionText` is what the binary printed for `--version` when the pick read it.
    case found(path: String, versionText: String?)
    case incompatible(String)
    case missing
}

// `archive` is the file a restore reads; a backup passes nil.
typealias NativeDumpToolSelector = @Sendable (
    _ binary: String,
    _ serverVersion: String?,
    _ archive: URL?,
    _ installed: [NativeDumpToolCandidate]
) -> NativeDumpToolSelection
