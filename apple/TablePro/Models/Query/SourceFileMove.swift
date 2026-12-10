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
        var volume = statfs()
        let parent = url.deletingLastPathComponent()
        guard parent.withUnsafeFileSystemRepresentation({ path in path.map { statfs($0, &volume) == 0 } ?? false }) else {
            return nil
        }
        var fsid = volume.f_fsid
        var buffer = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        guard fsgetpath(&buffer, buffer.count, &fsid, stamp.fileNumber) > 0,
              let path = buffer.withUnsafeBufferPointer({ $0.baseAddress.map { String(cString: $0) } })
        else { return nil }
        let moved = URL(fileURLWithPath: path)
        guard moved.standardizedFileURL.path != url.standardizedFileURL.path,
              !moved.pathComponents.contains(where: { $0 == ".Trash" || $0 == ".Trashes" }),
              FileStamp.read(moved) == stamp
        else { return nil }
        return moved
    }
}
