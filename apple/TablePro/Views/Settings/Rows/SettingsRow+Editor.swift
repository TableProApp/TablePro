import Foundation

extension SettingsRow {
    static let highlightCurrentLine = SettingsRow(
        "editor.highlight-current-line", .root(.editor), String(localized: "Highlight current line"),
        keywords: [String(localized: "Display")]
    )
    static let highlightCurrentStatement = SettingsRow(
        "editor.highlight-current-statement",
        .root(.editor),
        String(localized: "Highlight current statement"),
        detail: String(localized: "A faint band behind the statement the cursor is in.")
    )
    static let editorInvisibles = SettingsRow(
        "editor.show-invisibles", .root(.editor), String(localized: "Show invisible characters"), aliases: ["invisible", "whitespace"]
    )
    static let wordWrap = SettingsRow("editor.word-wrap", .root(.editor), String(localized: "Word wrap"), aliases: ["wrap"])
    static let lineNumbers = SettingsRow(
        "editor.line-numbers", .root(.editor), String(localized: "Show line numbers"), keywords: [String(localized: "Gutter")],
        aliases: ["gutter"]
    )
    static let runButtons = SettingsRow(
        "editor.run-buttons",
        .root(.editor),
        String(localized: "Run button beside each statement"),
        detail: String(localized: "Needs line numbers.")
    )
    static let codeFolding = SettingsRow(
        "editor.code-folding", .root(.editor), String(localized: "Code folding"), aliases: ["folding", "fold"]
    )
    static let keyBindings = SettingsRow(
        "editor.key-bindings", .root(.editor), String(localized: "Key bindings"), keywords: [String(localized: "Editing")],
        aliases: ["vim", "emacs"]
    )
    static let tabWidth = SettingsRow(
        "editor.tab-width", .root(.editor), String(localized: "Tab width"), aliases: ["indent", "spaces"]
    )
    static let keywordCase = SettingsRow(
        "editor.keyword-case",
        .root(.editor),
        String(localized: "Keyword case"),
        detail: String(localized: "The case completions use. UPPERCASE and lowercase also change keywords as you type."),
        aliases: ["uppercase", "lowercase", "completion"]
    )
    static let queryParameters = SettingsRow(
        "editor.query-parameters",
        .root(.editor),
        String(localized: "Query parameters"),
        detail: String(localized: "Asks for a value for each :name placeholder before the query runs."),
        aliases: ["parameters", "placeholder"]
    )

    static let editorRows: [SettingsRow] = [
        highlightCurrentLine, highlightCurrentStatement, editorInvisibles, wordWrap, lineNumbers, runButtons, codeFolding,
        keyBindings, tabWidth, keywordCase, queryParameters,
    ]
}
