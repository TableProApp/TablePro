import AppKit
import SwiftUI
import TableProGrammars
import TableProTheme

// No scroll view of its own: an inner one in the transcript's vertical scroll takes the scroll whenever the pointer
// crosses it (HIG Scroll views).
struct AIChatCodeBlockView: View, Equatable {
    @ObservedObject private var themeEngine = ThemeEngine.shared
    let code: String
    let language: String?
    // Plain text while the reply is still arriving, so a half-written block is not recolored on every flush.
    var isSettled: Bool = true
    // A statement an approval card shows runs from the card, so it offers no Insert.
    var offersInsert = true

    static func == (lhs: AIChatCodeBlockView, rhs: AIChatCodeBlockView) -> Bool {
        lhs.code == rhs.code
            && lhs.language == rhs.language
            && lhs.isSettled == rhs.isSettled
            && lhs.offersInsert == rhs.offersInsert
    }

    @State private var highlighted: (key: String, text: AttributedString)?
    @Environment(\.commandActions) private var actions

    // Content, not a card: the code on the editor's color, its language and actions in a plain row above it.
    var body: some View {
        let resolvedLanguage = Self.resolvedLanguage(hint: language, code: code)
        let codeLanguage = Self.codeLanguage(for: resolvedLanguage)
        VStack(alignment: .leading, spacing: 2) {
            header(
                resolvedLanguage: resolvedLanguage,
                isInsertable: offersInsert && codeLanguage.id != CodeLanguage.default.id
            )
            codeText(language: codeLanguage)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func header(resolvedLanguage: String?, isInsertable: Bool) -> some View {
        HStack(spacing: 4) {
            if let resolvedLanguage {
                Text(Self.languageName(resolvedLanguage))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }

            Spacer(minLength: 0)

            Button {
                ClipboardService.shared.writeText(code)
                AccessibilityAnnouncement.post(String(localized: "Copied to clipboard"))
            } label: {
                Label(String(localized: "Copy"), systemImage: "doc.on.doc")
            }
            .help(String(localized: "Copy"))

            if isInsertable {
                Button {
                    actions?.insertQueryFromAI(code)
                } label: {
                    Label(String(localized: "Insert"), systemImage: "square.and.pencil")
                }
                .disabled(actions == nil)
                .help(actions == nil
                    ? String(localized: "Open a connection to insert")
                    : String(localized: "Insert into editor"))
            }
        }
        .labelStyle(.iconControl)
        .buttonStyle(.borderless)
        .controlSize(.small)
    }

    private static func languageName(_ language: String) -> String {
        switch language.lowercased() {
        case "sql": "SQL"
        case "javascript", "js": "JavaScript"
        case "json": "JSON"
        default: language
        }
    }

    private func codeText(language: CodeLanguage) -> some View {
        let font = themeEngine.editorFonts.font
        let key = isSettled
            ? CodeBlockHighlighter.key(for: code, language: language, font: font, themeEngine: themeEngine)
            : nil
        let marked = key.flatMap { key in
            highlighted?.key == key ? highlighted?.text : CodeBlockHighlighter.cachedCode(forKey: key)
        }
        return Text(code.isEmpty ? AttributedString(" ") : marked ?? AttributedString(code))
            .font(Font(font))
            .themeForeground(.editorText, native: Color(nsColor: .textColor))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(8)
            .codeWellBackground()
            .task(id: key) {
                guard let key, marked == nil else { return }
                let text = await CodeBlockHighlighter.highlightedCode(
                    code,
                    language: language,
                    font: font,
                    key: key,
                    themeEngine: themeEngine
                )
                highlighted = (key, text)
            }
    }

    private static func resolvedLanguage(hint: String?, code: String) -> String? {
        if let hint, !hint.isEmpty {
            return hint
        }
        return detectLanguage(from: code)
    }

    // Reads only up to the first statement line, so a long block costs no more than a short one.
    nonisolated static func detectLanguage(from code: String) -> String? {
        var firstStatement: String?
        code.enumerateLines { line, stop in
            let trimmed = line.trimmingCharacters(in: .whitespaces)
            guard !trimmed.isEmpty, !trimmed.hasPrefix("--"), !trimmed.hasPrefix("/*") else { return }
            firstStatement = trimmed.uppercased()
            stop = true
        }
        guard let firstStatement else { return nil }

        let sqlPrefixes = [
            "SELECT ", "INSERT ", "UPDATE ", "DELETE ", "WITH ",
            "EXPLAIN ", "PRAGMA ", "CREATE ", "ALTER ", "DROP ",
            "TRUNCATE ", "BEGIN ", "COMMIT ", "ROLLBACK ", "GRANT ",
            "REVOKE ", "ANALYZE ", "SET ", "CALL ", "LOCK ",
            "MERGE ", "SHOW ", "DESCRIBE ", "DESC "
        ]
        if sqlPrefixes.contains(where: { firstStatement.hasPrefix($0) }) {
            return "sql"
        }
        if firstStatement.hasPrefix("DB.") {
            return "javascript"
        }
        return nil
    }

    private static func codeLanguage(for resolvedLanguage: String?) -> CodeLanguage {
        switch resolvedLanguage?.lowercased() {
        case "sql", "mysql", "postgresql", "postgres", "sqlite":
            return .sql
        case "javascript", "js", "mongodb", "mongo":
            return .javascript
        case "redis", "bash", "shell", "sh":
            return .bash
        default:
            return .default
        }
    }
}
