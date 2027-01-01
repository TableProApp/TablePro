namespace TablePro.Interop;

// SqlInsert writes a table's rows into that table and a query result's into query_results.
public enum ExportFormat
{
    Csv,
    Tsv,
    Json,
    JsonLines,
    Excel,
    Markdown,
    Html,
    Xml,
    SqlInsert,
}

public enum CsvExportDelimiter
{
    Comma,
    Semicolon,
    Tab,
    Pipe,
}

public enum CsvExportQuote
{
    Always,
    IfNeeded,
    Never,
}

public enum CsvExportLineBreak
{
    Lf,
    CrLf,
    Cr,
}

public enum CsvExportDecimal
{
    Period,
    Comma,
}

// The defaults write RFC 4180 CSV as written, with NULL as an empty field. Options are read for CSV and for TSV, whose
// delimiter is always a tab.
public sealed record CsvExportOptions(
    bool NullToEmpty = true,
    bool LineBreakToSpace = false,
    bool HeaderRow = true,
    bool SanitizeFormulas = false,
    CsvExportDelimiter Delimiter = CsvExportDelimiter.Comma,
    CsvExportQuote Quote = CsvExportQuote.IfNeeded,
    CsvExportLineBreak LineBreak = CsvExportLineBreak.Lf,
    CsvExportDecimal DecimalSeparator = CsvExportDecimal.Period)
{
    public static CsvExportOptions Default { get; } = new();
}
