//
//  ObjectCommentDraft.swift
//  TablePro
//

import Foundation

/// Empty or whitespace-only text removes the comment rather than storing it, which is what PostgreSQL
/// itself does with an empty string.
internal struct ObjectCommentDraft: Equatable {
    internal let original: String?
    internal var text: String

    // What the sheet opened with: the comment already staged for the object, else the server's.
    internal let baseline: String?

    // `staged` is .some once a comment is staged for the object, holding nil when the staged change removes it.
    internal init(original: String?, staged: String?? = .none) {
        let normalized = Self.normalized(original)
        self.original = normalized
        switch staged {
        case .some(let comment): baseline = Self.normalized(comment)
        case .none: baseline = normalized
        }
        self.text = baseline ?? ""
    }

    // Nil removes the comment.
    internal var commentToSave: String? {
        Self.normalized(text)
    }

    internal var hasChanges: Bool {
        commentToSave != baseline
    }

    // Back to the server's own comment: the staged change goes rather than writing what is already there.
    internal var matchesServer: Bool {
        commentToSave == original
    }

    internal var removesComment: Bool {
        original != nil && commentToSave == nil
    }

    internal static func normalized(_ comment: String?) -> String? {
        guard let comment, !comment.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return comment
    }
}
