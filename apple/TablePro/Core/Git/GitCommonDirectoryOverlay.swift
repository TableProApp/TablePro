//
//  GitCommonDirectoryOverlay.swift
//  TablePro
//

import Foundation

// A filter runs when a path's `filter` attribute names a driver the configuration defines, and another writer of the
// repository can define one after TablePro listed them. Nothing outranks `info/attributes` and its last line wins, so
// status gets GIT_COMMON_DIR pointed at a private folder: links to the repository's common directory, its own
// `info/attributes` ending in `* -filter`, and its own `config`. Git reads the repository format from that file without
// following includes, so it carries the format keys and then includes the real file by its full path, where a relative
// `include.path` still resolves.
internal struct GitCommonDirectoryOverlay: Sendable, Equatable {
    internal enum Refusal: Error, Equatable {
        case attributesNotRegularFile
        case attributesTooLarge
        case unwritableConfiguration
    }

    static let attributesLimit = 1_024 * 1_024
    // The repository's last line may lack its newline.
    static let filterOverride = Data("\n* -filter\n".utf8)

    private static let formatKeys = ["core.repositoryformatversion", "core.bare", "core.worktree"].map { Data($0.utf8) }
    private static let extensionsSection = Data("extensions.".utf8)

    let url: URL

    static func carriesFormat(_ entry: GitConfigEntry) -> Bool {
        formatKeys.contains(entry.key) || entry.key.starts(with: extensionsSection)
    }

    static func make(
        over commonDirectory: URL,
        format: [GitConfigEntry],
        in parent: URL = FileManager.default.temporaryDirectory
    ) throws -> GitCommonDirectoryOverlay {
        let manager = FileManager.default
        let overlay = GitCommonDirectoryOverlay(
            url: parent.appendingPathComponent("tablepro-git-\(UUID().uuidString)", isDirectory: true)
        )
        try manager.createDirectory(at: overlay.url, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        do {
            let realConfiguration = commonDirectory.appendingPathComponent("config")
            try configuration(format: format, including: realConfiguration).write(to: overlay.url.appendingPathComponent("config"))
            let info = overlay.url.appendingPathComponent("info", isDirectory: true)
            let repositoryInfo = commonDirectory.appendingPathComponent("info", isDirectory: true)
            try manager.createDirectory(at: info, withIntermediateDirectories: false)
            let attributes = try repositoryAttributes(at: repositoryInfo.appendingPathComponent("attributes"))
            try (attributes + filterOverride).write(to: info.appendingPathComponent("attributes"))
            try link((try? manager.contentsOfDirectory(atPath: repositoryInfo.path)) ?? [], of: repositoryInfo, into: info)
            try link(manager.contentsOfDirectory(atPath: commonDirectory.path), of: commonDirectory, into: overlay.url)
        } catch {
            overlay.remove()
            throw error
        }
        return overlay
    }

    // Removing the folder unlinks its links and leaves what they point to alone.
    func remove() {
        try? FileManager.default.removeItem(at: url)
    }

    static func configuration(format: [GitConfigEntry], including file: URL) throws -> Data {
        var text = Data()
        for entry in format {
            guard let lastDot = entry.key.lastIndex(of: UInt8(ascii: ".")),
                  let firstDot = entry.key.firstIndex(of: UInt8(ascii: ".")) else {
                throw Refusal.unwritableConfiguration
            }
            text += Data("[".utf8) + entry.key[..<firstDot]
            if firstDot != lastDot {
                text += Data(" \"".utf8) + (try escaped(entry.key[(firstDot + 1)..<lastDot], allowingControls: false))
                text += Data("\"".utf8)
            }
            text += Data("]\n\t".utf8) + entry.key[(lastDot + 1)...]
            if let value = entry.value {
                text += Data(" = \"".utf8) + (try escaped(value, allowingControls: true)) + Data("\"".utf8)
            }
            text += Data("\n".utf8)
        }
        text += Data("[include]\n\tpath = \"".utf8) + (try escaped(Data(file.path.utf8), allowingControls: true))
        text += Data("\"\n".utf8)
        return text
    }

    // Git's quoted value knows `\\`, `\"`, `\n`, `\t` and `\b`; any other control byte has no spelling, and a
    // subsection holds no line feed at all.
    private static func escaped(_ bytes: Data, allowingControls: Bool) throws -> Data {
        var result = Data()
        for byte in bytes {
            switch byte {
            case UInt8(ascii: "\\"), UInt8(ascii: "\""):
                result += [UInt8(ascii: "\\"), byte]
            case 0x0A where allowingControls:
                result += [UInt8(ascii: "\\"), UInt8(ascii: "n")]
            case 0x09 where allowingControls:
                result += [UInt8(ascii: "\\"), UInt8(ascii: "t")]
            case 0x08 where allowingControls:
                result += [UInt8(ascii: "\\"), UInt8(ascii: "b")]
            case ..<0x20:
                throw Refusal.unwritableConfiguration
            default:
                result.append(byte)
            }
        }
        return result
    }

    // The overlay's own `config`, `info` and `attributes` are already in place, and a link cannot take a name in use.
    // Leaving that to the file system also covers `Info` on a volume that does not tell case apart.
    private static func link(_ names: [String], of directory: URL, into folder: URL) throws {
        for name in names {
            let target = directory.appendingPathComponent(name).path
            guard symlink(target, folder.appendingPathComponent(name).path) == 0 || errno == EEXIST else {
                throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)
            }
        }
    }

    // A writer of the repository can leave a pipe here, and an open without O_NONBLOCK would wait for its other end.
    private static func repositoryAttributes(at url: URL) throws -> Data {
        let descriptor = open(url.path, O_RDONLY | O_NONBLOCK | O_CLOEXEC)
        guard descriptor >= 0 else {
            let failure = errno
            guard failure == ENOENT || failure == ENOTDIR else {
                throw POSIXError(POSIXErrorCode(rawValue: failure) ?? .EIO)
            }
            return Data()
        }
        let handle = FileHandle(fileDescriptor: descriptor, closeOnDealloc: true)
        var info = stat()
        guard fstat(descriptor, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { throw Refusal.attributesNotRegularFile }
        let data = try handle.read(upToCount: attributesLimit + 1) ?? Data()
        guard data.count <= attributesLimit else { throw Refusal.attributesTooLarge }
        return data
    }
}
