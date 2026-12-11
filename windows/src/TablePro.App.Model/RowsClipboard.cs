using TablePro.Interop;

namespace TablePro.App.Model;

// What Copy As writes, past the grid's own Copy and Copy with Headers (windows/docs/decisions/0039).
public enum CopyAs
{
    Csv,
    CsvWithHeaders,
    Json,
    Markdown,
    Insert,
    InClause,
}

// Where a paste starts: the focused cell, none in an empty grid, and the set's columns as the grid shows them from the
// cell's on, the hidden ones left out.
public sealed record PasteTarget(int Row, int Column, IReadOnlyList<int> InOrder)
{
    public bool AtCell => Row >= 0 && Column >= 0;
}

public abstract record PasteOutcome
{
    private PasteOutcome()
    {
    }

    public sealed record NoRows : PasteOutcome
    {
        public static NoRows Instance { get; } = new();
    }

    // More than a paste reads at once; Import CSV takes large amounts of data.
    public sealed record TooLarge : PasteOutcome
    {
        public static TooLarge Instance { get; } = new();
    }

    public sealed record Unreadable : PasteOutcome
    {
        public static Unreadable Instance { get; } = new();
    }

    // The clipboard, or the program that filled it, did not answer.
    public sealed record Failed : PasteOutcome
    {
        public static Failed Instance { get; } = new();
    }

    public sealed record TooWide(long Line, long Limit) : PasteOutcome;

    public sealed record Refused(CsvRowFault Fault) : PasteOutcome;

    // The tab read other rows or columns while the paste was read.
    public sealed record Changed : PasteOutcome
    {
        public static Changed Instance { get; } = new();
    }

    public sealed record Cancelled : PasteOutcome
    {
        public static Cancelled Instance { get; } = new();
    }

    public sealed record Rejected(EditRefusal Refusal) : PasteOutcome;

    public sealed record ValueSet(int Row, int Column) : PasteOutcome;

    public sealed record Pasted(int FirstRow, long Count, long Skipped) : PasteOutcome;
}

// A copy taken on the UI thread: Render runs on the pool, and IsCurrent, back on the UI thread, says the rows it named by
// place are still the ones shown, with no edit made since.
public sealed record PendingCopy(Func<GridCopy> Render, Func<bool> IsCurrent);

// A tab whose grid shows a set's rows: what Copy As writes, the cells its plain copies offer and a paste of rows.
public interface IRowsClipboard
{
    bool CanCopyAs(CopyAs format);

    // rows are grid rows and columns the set's in the order the grid shows them.
    PendingCopy? CopyAs(CopyAs format, IReadOnlyList<int> rows, IReadOnlyList<int> columns, int inClauseColumn);

    Func<string?>? CopyCells(IReadOnlyList<int> rows, IReadOnlyList<int> columns, bool withHeaders);

    bool CanPaste { get; }

    // Rows go in as new rows after the grid's, one undo step; one value alone goes into the target's cell. The target is
    // taken before the clipboard is read, so the paste goes where it was asked for.
    Task<PasteOutcome> PasteAsync(Func<Task<(PasteSource? Source, PasteOutcome? Ended)>> clipboard, PasteTarget target);
}

// Copy As and a paste of rows over a tab's rows: through its editor, so pending edits copy as the grid shows them and
// pasted rows are pending inserts (core ADR 0093); a result no editor holds copies what was read.
internal static class RowsClipboard
{
    public static bool CanCopy(CopyAs format, TableEdits? edits, ResultSet? shown, ITabSession session) => format switch
    {
        CopyAs.Insert => edits is { CopiesInserts: true },
        CopyAs.InClause => (edits is not null || shown is not null) && session.SpeaksSql,
        _ => edits is not null || shown is not null,
    };

    // rows are grid rows, columns the set's in display order; current gives the tab's edits and set as they are then.
    public static PendingCopy? Copy(
        CopyAs format,
        TableEdits? edits,
        ResultSet? shown,
        ITabSession session,
        IReadOnlyList<int> rows,
        IReadOnlyList<int> columns,
        int inClauseColumn,
        Func<(TableEdits? Edits, ResultSet? Shown)> current)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        ArgumentNullException.ThrowIfNull(current);
        if (!CanCopy(format, edits, shown, session) || rows.Count == 0)
        {
            return null;
        }

        var version = edits?.Version;
        bool IsCurrent() => current() is var now
            && ReferenceEquals(now.Edits, edits)
            && ReferenceEquals(now.Shown, shown)
            && now.Edits?.Version == version;

        if (edits is not null)
        {
            var render = format switch
            {
                CopyAs.Insert => edits.CopyAsInsert(rows, columns),
                CopyAs.InClause => edits.CopyInClause(rows, inClauseColumn),
                _ => edits.Copy(rows, columns, FormatOf(format)),
            };
            return new PendingCopy(render, IsCurrent);
        }

        var set = shown!;
        long[] places = [.. rows.Select(row => (long)row)];
        int[] picked = [.. columns];
        return new PendingCopy(
            format == CopyAs.InClause
                ? () => session.CopyInClause(set, places, inClauseColumn)
                : () => set.Copy(places, picked, FormatOf(format)),
            IsCurrent);
    }

    // The cells a plain copy offers beside its text, so a paste reads each value and NULL back exactly.
    public static Func<string?>? Cells(
        TableEdits? edits, ResultSet? shown, IReadOnlyList<int> rows, IReadOnlyList<int> columns, bool withHeaders)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        var format = withHeaders ? GridCopyFormat.TsvWithHeaders : GridCopyFormat.Tsv;
        if (edits is not null)
        {
            var copy = edits.Copy(rows, columns, format);
            return () => copy().Cells;
        }

        if (shown is null)
        {
            return null;
        }

        long[] places = [.. rows.Select(row => (long)row)];
        int[] picked = [.. columns];
        return () => shown.Copy(places, picked, format).Cells;
    }

    // clipboard reads what the paste takes, or the outcome that ends it there; same says the tab still edits the rows
    // the paste was asked for, and refusal what stops an edit now.
    public static async Task<PasteOutcome> PasteAsync(
        EditedRows editing,
        Func<Task<(PasteSource? Source, PasteOutcome? Ended)>> clipboard,
        PasteTarget target,
        Func<long, Task<bool>> confirm,
        Func<bool> same,
        Func<EditRefusal?> refusal)
    {
        ArgumentNullException.ThrowIfNull(editing);
        ArgumentNullException.ThrowIfNull(clipboard);
        ArgumentNullException.ThrowIfNull(target);
        // A cell is named by its place, which a delete or an undo while the paste is read moves to another row.
        var version = editing.Edits.Version;
        var (source, ended) = await clipboard().ConfigureAwait(true);
        if (ended is not null || source is null)
        {
            return ended ?? PasteOutcome.NoRows.Instance;
        }

        if (!same())
        {
            return PasteOutcome.Changed.Instance;
        }

        PasteRead read;
        try
        {
            read = await editing.Edits.ReadPasteAsync(source, target.InOrder, target.AtCell).ConfigureAwait(true);
        }
        catch (ObjectDisposedException)
        {
            return PasteOutcome.Changed.Instance;
        }
        catch (TableProException exception)
        {
            return new PasteOutcome.Rejected(new EditRefusal.Invalid(exception.Error));
        }

        if (read is PasteRead.Rows rows)
        {
            using (rows.Pasted)
            {
                return await InsertAsync(editing, rows.Pasted, confirm, same, refusal).ConfigureAwait(true);
            }
        }

        if (!same())
        {
            return PasteOutcome.Changed.Instance;
        }

        return read switch
        {
            PasteRead.Empty => PasteOutcome.NoRows.Instance,
            PasteRead.TooLarge => PasteOutcome.TooLarge.Instance,
            PasteRead.TooWide wide => new PasteOutcome.TooWide(wide.Line, wide.Limit),
            PasteRead.Refused refused => new PasteOutcome.Refused(refused.Fault),
            PasteRead.Value when editing.Edits.Version != version => PasteOutcome.Changed.Instance,
            PasteRead.Value value when target.AtCell => refusal() is { } stopped
                ? new PasteOutcome.Rejected(stopped)
                : editing.PasteValue(target.Row, target.Column, value.Text) is { } refused
                    ? new PasteOutcome.Rejected(refused)
                    : new PasteOutcome.ValueSet(target.Row, target.Column),
            _ => PasteOutcome.Unreadable.Instance,
        };
    }

    private static async Task<PasteOutcome> InsertAsync(
        EditedRows editing,
        IPastedRows rows,
        Func<long, Task<bool>> confirm,
        Func<bool> same,
        Func<EditRefusal?> refusal)
    {
        if (!same())
        {
            return PasteOutcome.Changed.Instance;
        }

        if (rows.Count == 0)
        {
            return PasteOutcome.NoRows.Instance;
        }

        if (rows.AsksFirst && !await confirm(rows.Count).ConfigureAwait(true))
        {
            return PasteOutcome.Cancelled.Instance;
        }

        // The question gave the tab time to read other rows or start a save.
        if (!same())
        {
            return PasteOutcome.Changed.Instance;
        }

        if (refusal() is { } stopped)
        {
            return new PasteOutcome.Rejected(stopped);
        }

        try
        {
            return new PasteOutcome.Pasted(editing.Edits.InsertPasted(rows), rows.Count, rows.Skipped);
        }
        catch (TableProException exception) when (exception.Code == "edit.paste_changed")
        {
            return PasteOutcome.Changed.Instance;
        }
        catch (TableProException exception)
        {
            return new PasteOutcome.Rejected(new EditRefusal.Invalid(exception.Error));
        }
    }

    private static GridCopyFormat FormatOf(CopyAs format) => format switch
    {
        CopyAs.Csv => GridCopyFormat.Csv,
        CopyAs.CsvWithHeaders => GridCopyFormat.CsvWithHeaders,
        CopyAs.Json => GridCopyFormat.Json,
        CopyAs.Markdown => GridCopyFormat.Markdown,
        _ => throw new ArgumentOutOfRangeException(nameof(format)),
    };
}
