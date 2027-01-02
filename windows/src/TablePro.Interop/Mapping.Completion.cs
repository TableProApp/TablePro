using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    // Both enums list the grammars in the core's order.
    public static Native.SqlGrammarTag Grammar(SqlGrammar grammar) => Enum.IsDefined(grammar)
        ? (Native.SqlGrammarTag)(int)grammar
        : throw new ArgumentOutOfRangeException(nameof(grammar), grammar, "Not a grammar the core knows.");

    public static SqlGrammar Grammar(Native.SqlGrammarTag grammar) => (SqlGrammar)(int)grammar;

    public static CompletionItem CompletionItem(Native.CompletionItem item) => new(
        item.Label,
        item.InsertText,
        item.Kind switch
        {
            Native.CompletionKindTag.Schema => CompletionKind.Schema,
            Native.CompletionKindTag.Table => CompletionKind.Table,
            Native.CompletionKindTag.View => CompletionKind.View,
            Native.CompletionKindTag.MaterializedView => CompletionKind.MaterializedView,
            Native.CompletionKindTag.Column => CompletionKind.Column,
            Native.CompletionKindTag.Function => CompletionKind.Function,
            Native.CompletionKindTag.Snippet => CompletionKind.Snippet,
            _ => CompletionKind.Keyword,
        },
        item.DataType,
        item.Table is { } table ? new TableName(table.Schema, table.Name) : null,
        [.. item.Matched.Select(span => new MatchedSpan(checked((int)span.Start), checked((int)span.Length)))],
        item.SnippetName);
}
