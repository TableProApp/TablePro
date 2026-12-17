using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// Tab visits the fields in this order. A number written twice is one field with a range per copy, in the text's order;
// a choice field starts at its first choice.
public sealed record SqlSnippetField(int Number, IReadOnlyList<Range> Ranges, IReadOnlyList<string> Choices);

// What a snippet writes, in UTF-16 units of Text. A null Final puts the caret at the end of the text.
public sealed record SqlSnippet(string Text, IReadOnlyList<SqlSnippetField> Fields, Range? Final)
{
    // A saved query's keyword or a built-in, read as every app reads it (core ADR 0129). Text with no field goes in as
    // written, with the caret at its first ";;", else inside a closing "()", else at the end.
    public static SqlSnippet Read(string template)
    {
        ArgumentNullException.ThrowIfNull(template);
        var read = CoreCall.Run(() => Native.CoreMethods.ReadSnippet(template));
        return new SqlSnippet(
            read.Text,
            [.. read.Fields.Select(field => new SqlSnippetField(
                checked((int)field.Number),
                [.. field.Ranges.Select(ToRange)],
                [.. field.Choices]))],
            read.FinalRange is { } final ? ToRange(final) : null);
    }

    private static Range ToRange(Native.SnippetRange range) =>
        new(checked((int)range.Start), checked((int)range.End));
}
