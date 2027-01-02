//
//  LiveNotice.swift
//  TablePro
//

import Foundation
import TableProFFI

// What editing together has to say above the text. One at a time, and what keeps the person from going on comes first.
internal enum LiveNotice: Equatable {
    case ended(LiveEditingEnd)
    case stopped(LiveEditingEnd)
    case conflict
    case olderKey
    case textMoved
    case sendingStopped
    case tooLong
    case notStored
    case changedWhileAway
    case uncompared([String])
    case unconfirmed

    static func of(_ state: LiveStateInfo, _ read: LiveReading) -> LiveNotice? {
        if case .stopped(let code, true) = state.phase {
            return .stopped(LiveEditingEnd(code: code, hadJoined: read.hasJoined))
        }
        if state.conflict { return .conflict }
        if state.undecided || read.isUnderOlderKey { return .olderKey }
        if read.hasMovedText { return .textMoved }
        if state.sendingStopped { return .sendingStopped }
        if state.tooLong { return .tooLong }
        if state.notStored != nil { return .notStored }
        if read.hasChangedWhileAway { return .changedWhileAway }
        let uncompared = state.people.filter(\.uncompared).map(\.account)
        if !uncompared.isEmpty { return .uncompared(uncompared) }
        return state.unconfirmed && !read.hasReadUnconfirmed ? .unconfirmed : nil
    }
}

// What the person has still to read, has read, or was in.
internal struct LiveReading: Equatable {
    var hasJoined = false
    var isUnderOlderKey = false
    var hasMovedText = false
    var hasChangedWhileAway = false
    var hasReadUnconfirmed = false
}
