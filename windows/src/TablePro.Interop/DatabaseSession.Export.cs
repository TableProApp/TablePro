using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A file appears whole or not at all: the core writes beside it and renames once the last row is in.
public sealed partial class DatabaseSession
{
    // Only the first visibleColumns columns, since a table page carries row addresses after them. SqlInsert with no
    // table writes into query_results, as the macOS app names a query result's table.
    public async Task<long> ExportRowsAsync(
        ResultSet rows,
        int visibleColumns,
        ExportFormat format,
        CsvExportOptions? csv,
        TableName? table,
        string path,
        IProgress<long>? progress = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(visibleColumns);
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        var target = table is null ? null : Mapping.Table(table);
        using var counter = new Native.ExportProgress();
        var written = await CoreProgress.FollowAsync(
                CoreCall.RunAsync(
                    token => Handle.ExportRows(
                        rows.Handle,
                        checked((uint)visibleColumns),
                        NativeFormat(format),
                        NativeOptions(csv),
                        target,
                        path,
                        counter,
                        token),
                    cancellationToken),
                () => Mapping.Count(counter.Rows()),
                progress)
            .ConfigureAwait(false);
        return Mapping.Count(written);
    }

    // Every row the filter selects, in the sort's order, read on a connection of its own.
    public async Task<long> ExportTableAsync(
        TableName table,
        ColumnSort? sort,
        TableFilter? filter,
        ExportFormat format,
        CsvExportOptions? csv,
        string path,
        IProgress<long>? progress = null,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(table);
        ArgumentException.ThrowIfNullOrEmpty(path);
        Utf8Text.RequirePath(path);
        var nativeSort = sort is null ? null : new Native.ColumnSort(checked((uint)sort.Column), sort.Ascending);
        var nativeFilter = filter is null ? null : Mapping.Filter(filter);
        using var counter = new Native.ExportProgress();
        var written = await CoreProgress.FollowAsync(
                CoreCall.RunAsync(
                    token => Handle.ExportTable(
                        Mapping.Table(table),
                        nativeSort,
                        nativeFilter,
                        NativeFormat(format),
                        NativeOptions(csv),
                        path,
                        counter,
                        token),
                    cancellationToken),
                () => Mapping.Count(counter.Rows()),
                progress)
            .ConfigureAwait(false);
        return Mapping.Count(written);
    }

    private static Native.ExportFormatTag NativeFormat(ExportFormat format) => format switch
    {
        ExportFormat.Csv => Native.ExportFormatTag.Csv,
        ExportFormat.Tsv => Native.ExportFormatTag.Tsv,
        ExportFormat.Json => Native.ExportFormatTag.Json,
        ExportFormat.JsonLines => Native.ExportFormatTag.JsonLines,
        ExportFormat.Excel => Native.ExportFormatTag.Excel,
        ExportFormat.Markdown => Native.ExportFormatTag.Markdown,
        ExportFormat.Html => Native.ExportFormatTag.Html,
        ExportFormat.Xml => Native.ExportFormatTag.Xml,
        ExportFormat.SqlInsert => Native.ExportFormatTag.SqlInsert,
        _ => throw new ArgumentOutOfRangeException(nameof(format), format, "An export format the core does not know."),
    };

    private static Native.CsvExportOptions? NativeOptions(CsvExportOptions? options) => options is null
        ? null
        : new(
            options.NullToEmpty,
            options.LineBreakToSpace,
            options.HeaderRow,
            options.SanitizeFormulas,
            options.Delimiter switch
            {
                CsvExportDelimiter.Semicolon => Native.CsvExportDelimiter.Semicolon,
                CsvExportDelimiter.Tab => Native.CsvExportDelimiter.Tab,
                CsvExportDelimiter.Pipe => Native.CsvExportDelimiter.Pipe,
                _ => Native.CsvExportDelimiter.Comma,
            },
            options.Quote switch
            {
                CsvExportQuote.Always => Native.CsvExportQuote.Always,
                CsvExportQuote.Never => Native.CsvExportQuote.Never,
                _ => Native.CsvExportQuote.IfNeeded,
            },
            options.LineBreak switch
            {
                CsvExportLineBreak.CrLf => Native.CsvExportLineBreak.CrLf,
                CsvExportLineBreak.Cr => Native.CsvExportLineBreak.Cr,
                _ => Native.CsvExportLineBreak.Lf,
            },
            options.DecimalSeparator switch
            {
                CsvExportDecimal.Comma => Native.CsvExportDecimal.Comma,
                _ => Native.CsvExportDecimal.Period,
            });
}
