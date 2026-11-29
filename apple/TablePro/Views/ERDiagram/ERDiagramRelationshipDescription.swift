import AppKit

// A relationship's help tag: the constraint, then one column pair per line, as the HIG keeps each
// tag line short and without ending punctuation.
enum ERDiagramRelationshipDescription {
    static func toolTip(for edge: EREdge) -> String {
        var lines: [String] = []
        if edge.cardinality == .manyToMany {
            lines.append(String(format: String(localized: "Many-to-many through %@"), edge.fkName))
        } else {
            if !edge.fkName.isEmpty {
                lines.append(edge.fkName)
            }
            lines += edge.columns.map { "\(edge.fromTable).\($0.from) → \(edge.toTable).\($0.to)" }
        }
        switch edge.stagedEdit {
        case .added:
            lines.append(String(localized: "Added, not saved yet"))
        case .dropped:
            lines.append(String(localized: "Deleted, not saved yet"))
        case .modified:
            lines.append(String(localized: "Changed, not saved yet"))
        case nil:
            break
        }
        return lines.joined(separator: "\n")
    }
}

// AppKit holds a tooltip owner weakly and asks it for the text when the tag shows, so the scene view
// keeps one and answers from the routes it drew.
@MainActor
final class ERDiagramRelationshipToolTips: NSObject, NSViewToolTipOwner {
    var text: (CGPoint) -> String = { _ in "" }

    func view(
        _ view: NSView,
        stringForToolTip tag: NSView.ToolTipTag,
        point: NSPoint,
        userData data: UnsafeMutableRawPointer?
    ) -> String {
        text(point)
    }
}
