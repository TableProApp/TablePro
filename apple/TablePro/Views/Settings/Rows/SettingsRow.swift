import Foundation

struct SettingsRowID: Hashable, Sendable {
    let rawValue: String
}

// One row of a pane or page. The view takes its label and detail from here and search indexes the same text, so a
// search finds what the pane shows and lands on it. Keywords are other visible words, such as the section header;
// aliases are English terms searchable in every language.
struct SettingsRow: Hashable, Sendable {
    let id: SettingsRowID
    let location: SettingsLocation
    let title: String
    let detail: String?
    let keywords: [String]
    let aliases: [String]

    init(
        _ id: String,
        _ location: SettingsLocation,
        _ title: String,
        detail: String? = nil,
        keywords: [String] = [],
        aliases: [String] = []
    ) {
        self.id = SettingsRowID(rawValue: id)
        self.location = location
        self.title = title
        self.detail = detail
        self.keywords = keywords
        self.aliases = aliases
    }

    static func == (lhs: SettingsRow, rhs: SettingsRow) -> Bool { lhs.id == rhs.id }
    func hash(into hasher: inout Hasher) { hasher.combine(id) }

    // Search lists these.
    static var all: [SettingsRow] {
        generalRows + appearanceRows + notificationsRows + editorRows + dataRows + connectionsRows + aiRows
    }

    // A drill row: a link or a pane alias can land on it, while search opens its page instead.
    static func drill(_ page: SettingsPage) -> SettingsRow {
        SettingsRow("drill.\(page.parent.urlIdentifier).\(page.urlIdentifier)", .root(page.parent), page.title)
    }

    private static let byID: [SettingsRowID: SettingsRow] = Dictionary(
        (all + SettingsPage.allCases.map(drill)).map { ($0.id, $0) },
        uniquingKeysWith: { first, _ in first }
    )

    static func row(for id: SettingsRowID) -> SettingsRow? {
        byID[id]
    }
}
