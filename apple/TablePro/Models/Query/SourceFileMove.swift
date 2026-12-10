//
//  SourceFileMove.swift
//  TablePro
//

import Darwin
import Foundation
import TableProUtilities

// Where a file tab's file went once its path stopped answering: the same file, found by its id on the volume it was on
// (fsgetpath, sys/fsgetpath.h), as a document follows its file through a rename or a move in Finder. The id alone can
// be reused after a delete, so the size and modification time must match too, and a file in a Trash counts as deleted.
internal enum SourceFileMove {
    nonisolated static func currentURL(of stamp: FileStamp, formerly url: URL) -> URL? {
        guard var fsid = volumeID(near: url) else { return nil }
        var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        guard fsgetpath(&buffer, buffer.count, &fsid, stamp.fileNumber) > 0,
              let path = buffer.withUnsafeBufferPointer({ $0.baseAddress.map { String(cString: $0) } })
        else { return nil }
        let moved = URL(fileURLWithPath: path)
        guard moved.standardizedFileURL.path != url.standardizedFileURL.path,
              !moved.pathComponents.contains(where: { $0 == ".Trash" || $0 == ".Trashes" }),
              FileStamp.read(moved) == stamp,
              moved.lastPathComponent == url.lastPathComponent || wasRenamedSinceLastWrite(moved)
        else { return nil }
        return moved
    }

    // The nearest folder still there names the volume: a renamed parent folder moves the file with it.
    nonisolated private static func volumeID(near url: URL) -> fsid_t? {
        var folder = url.deletingLastPathComponent()
        while true {
            var volume = statfs()
            if folder.withUnsafeFileSystemRepresentation({ path in path.map { statfs($0, &volume) == 0 } ?? false }) {
                return volume.f_fsid
            }
            let parent = folder.deletingLastPathComponent()
            guard parent.path != folder.path else { return nil }
            folder = parent
        }
    }

    // A file found under another name was renamed, which sets its change time past its last write, or it is the file a
    // deleted symlink pointed at, whose stamp was read through the link and matches all the same. A file that kept its
    // name moved with its folder, which leaves its own times alone.
    nonisolated private static func wasRenamedSinceLastWrite(_ url: URL) -> Bool {
        var info = stat()
        guard url.withUnsafeFileSystemRepresentation({ path in path.map { stat($0, &info) == 0 } ?? false }) else {
            return false
        }
        return (info.st_ctimespec.tv_sec, info.st_ctimespec.tv_nsec) > (info.st_mtimespec.tv_sec, info.st_mtimespec.tv_nsec)
    }
}
