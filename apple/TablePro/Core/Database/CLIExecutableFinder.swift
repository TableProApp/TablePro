//
//  CLIExecutableFinder.swift
//  TablePro
//

import Foundation
import TableProProcess

enum CLIExecutableFinder {
    // After the app's own PATH. `~/.local/bin` is where the AWS CLI installer puts a per-user install.
    static var extraFolders: [String] {
        [
            (NSHomeDirectory() as NSString).appendingPathComponent(".local/bin"),
            "/usr/local/mysql/bin",
            "/Applications/Postgres.app/Contents/Versions/latest/bin",
            (NSHomeDirectory() as NSString).appendingPathComponent("google-cloud-sdk/bin"),
        ]
    }

    // Where a bare tool name is looked for, besides the PATH the app was started with.
    static var searchFolders: [String] {
        ProcessEnvironment.toolSearchPaths + extraFolders
    }

    static func findExecutable(_ name: String) -> String? {
        let environment = ProcessEnvironment.addingToolSearchPaths(to: ProcessInfo.processInfo.environment)
        if let path = ProcessEnvironment.executable(named: name, in: environment) {
            return path
        }
        return ProcessEnvironment.executable(named: name, in: ["PATH": extraFolders.joined(separator: ":")])
    }
}
