import TableProPluginKit

// Who spells a regex filter. `SQLDialectDescriptor.RegexSyntax` names the forms a dialect can declare, and an engine
// outside them says here what writes one instead.
enum RegexFilterSyntax: Sendable {
    // The dialect's `regexSyntax`, so nothing where that is `.unsupported`.
    case dialect
    // GoogleSQL's `REGEXP_CONTAINS` over the column read as text.
    case regexpContains
    // Only the driver, in the page it builds: the host cannot tell which form the connected database takes.
    case driver
}

extension PluginMetadataSnapshot {
    // An engine with no SQL dialect filters in its driver, which matches or refuses a pattern itself.
    var supportsRegexFilters: Bool {
        editor.sqlDialect == nil || hostWritesRegexFilters || capabilities.regexFilters == .driver
    }

    // Whether SQL the host writes itself, such as a join, can hold a regex.
    var hostWritesRegexFilters: Bool {
        guard let dialect = editor.sqlDialect else { return false }
        return dialect.regexSyntax != .unsupported || capabilities.regexFilters == .regexpContains
    }
}
