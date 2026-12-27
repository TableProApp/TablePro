using TablePro.Interop;

namespace TablePro.App.Model;

public enum ScriptLineKind
{
    Rows,
    Command,
    Notice,
    NoticesCut,
    Failed,
    TimedOut,
    Cancelled,

    // Something the planner noticed before sending, as a string that never ends; the text is still sent.
    Warning,

    // Never sent: a batch before it failed under Stop the script, or the run was stopped first.
    NotRun,
}

// One line of a script run's results list. Batch is null for a warning about the script; Entry is the core's line.
public sealed class ScriptLine
{
    internal ScriptLine(ScriptLineKind kind, int? batch, string preview, ScriptEntry? entry, TimeSpan elapsed)
    {
        Kind = kind;
        Batch = batch;
        Preview = preview;
        Entry = entry;
        Elapsed = elapsed;
    }

    public ScriptLineKind Kind { get; }

    public int? Batch { get; }

    public string Preview { get; }

    public ScriptEntry? Entry { get; }

    // The batch's whole time, every repeat of it included.
    public TimeSpan Elapsed { get; }

    public ScriptWarning? Warning { get; internal init; }

    // The editor line the warning's construct opens on, from 1.
    public int WarningLine { get; internal init; }

    // The run let go of the set's rows under Results kept per run, so they can no longer be shown.
    public bool Released { get; internal set; }

    public int? SetIndex => (Entry as ScriptEntry.ResultSet)?.SetIndex;

    public bool IsFailure => Kind is ScriptLineKind.Failed or ScriptLineKind.TimedOut;
}

// The results list of one Run All, built as the batches report, as the Linux app's run log is. Offsets count in the
// text planned, which is the editor's document text.
public sealed class ScriptLog
{
    private const int PreviewLength = 60;

    private readonly List<ScriptLine> _lines = [];
    private readonly Dictionary<int, int> _lineOfSet = [];

    // The rows lines whose sets the run still holds, oldest first, for the kept limit.
    private readonly Queue<ScriptLine> _held = [];
    private readonly int _kept;
    private int _nextBatch;

    // kept past 0 holds only the newest sets with rows, as Results kept per run asks.
    public ScriptLog(string text, IReadOnlyList<PlannedBatch> batches, IReadOnlyList<ScriptWarning> warnings, int kept = 0)
    {
        ArgumentNullException.ThrowIfNull(text);
        ArgumentNullException.ThrowIfNull(batches);
        ArgumentNullException.ThrowIfNull(warnings);
        Batches = batches;
        _kept = Math.Max(kept, 0);
        foreach (var warning in warnings)
        {
            var start = Math.Clamp(warning.Start, 0, text.Length);
            _lines.Add(new ScriptLine(ScriptLineKind.Warning, null, string.Empty, null, TimeSpan.Zero)
            {
                Warning = warning,
                WarningLine = text.AsSpan(0, start).Count('\n') + 1,
            });
        }
    }

    public IReadOnlyList<PlannedBatch> Batches { get; }

    public IReadOnlyList<ScriptLine> Lines => _lines;

    public bool IsFinished { get; private set; }

    public TransactionState Transaction { get; private set; } = TransactionState.Unknown;

    public bool Lost { get; private set; }

    // The lines already say what went with the lost connection.
    public bool LossTold { get; private set; }

    // The batches' times summed, as the Linux app's log adds them.
    public TimeSpan Elapsed { get; private set; }

    public int ResultSetCount => _lines.Count(line => line.Kind == ScriptLineKind.Rows);

    // The rows of the first result, as a single run's count is the shown set's.
    public long RowCount =>
        _lines.FirstOrDefault(line => line.Kind == ScriptLineKind.Rows)?.Entry is ScriptEntry.ResultSet set
            ? set.Retained
            : 0;

    // The counts the batches' commands reported, summed; null when none reported one.
    public long? RowsAffected
    {
        get
        {
            long? counted = null;
            foreach (var line in _lines)
            {
                if (line.Entry is ScriptEntry.Command { RowsAffected: { } rows })
                {
                    counted = (counted ?? 0) + rows;
                }
            }

            return counted;
        }
    }

    public ScriptLine? FirstFailure => _lines.FirstOrDefault(line => line.IsFailure);

    // Where the grid goes once the kept limit lets go of the rows it showed.
    public int? NewestHeld
    {
        get
        {
            var index = _lines.FindLastIndex(line => line is { Kind: ScriptLineKind.Rows, Released: false });
            return index >= 0 ? index : null;
        }
    }

    // The line a set's rows came on; null for a set the log does not list.
    public int? LineOf(int setIndex) => _lineOfSet.TryGetValue(setIndex, out var index) ? index : null;

    // Read as the lines come, so a long script costs the new lines only: the first result held from first on.
    public int? FirstHeldFrom(int first)
    {
        for (var index = Math.Max(first, 0); index < _lines.Count; index++)
        {
            if (_lines[index] is { Kind: ScriptLineKind.Rows, Released: false })
            {
                return index;
            }
        }

        return null;
    }

    // The first failure, else the first result whose rows the run still holds, else the first line; null for an empty
    // list.
    public int? FirstToShow
    {
        get
        {
            var failed = _lines.FindIndex(line => line.IsFailure);
            if (failed >= 0)
            {
                return failed;
            }

            var rows = _lines.FindIndex(line => line is { Kind: ScriptLineKind.Rows, Released: false });
            return rows >= 0 ? rows : _lines.Count > 0 ? 0 : null;
        }
    }

    // One failed or timed out batch fails the run as it does in the history; a stop is a cancel. Null until Finished.
    public QueryOutcome? Outcome
    {
        get
        {
            if (!IsFinished)
            {
                return null;
            }

            switch (FirstFailure?.Entry)
            {
                case ScriptEntry.Failed failed:
                    return new QueryOutcome.Failed(failed.Error);
                case ScriptEntry.TimedOut timedOut:
                    return new QueryOutcome.TimedOut(timedOut.ServerCancelled);
                default:
                    break;
            }

            var stopped = _lines.Any(line => line.Kind == ScriptLineKind.Cancelled)
                || (_lines.Any(line => line.Kind == ScriptLineKind.NotRun) && FirstFailure is null);
            return stopped ? new QueryOutcome.Cancelled() : new QueryOutcome.Completed(Elapsed);
        }
    }

    // The text batch sent, for Fix with AI.
    public string? Statement(int batch) => batch >= 0 && batch < Batches.Count ? Batches[batch].Batch.Text : null;

    // Where a failure the server placed sits in the document, as Go to error shows it.
    public int? ErrorOffset(ScriptLine line)
    {
        ArgumentNullException.ThrowIfNull(line);
        if (line.Batch is not { } index || index >= Batches.Count
            || line.Entry is not ScriptEntry.Failed { ErrorChar: { } position })
        {
            return null;
        }

        var planned = Batches[index];
        var into = position - planned.Batch.ErrorBase;
        return into < 0 || into > int.MaxValue - 1
            ? null
            : QueryTab.ErrorOffset(planned.Start, planned.Batch.Text, (int)into + 1);
    }

    // The lines the event added start at the returned index. released lists the sets the kept limit let go of.
    public int Apply(ScriptEvent scriptEvent, out IReadOnlyList<int> released)
    {
        ArgumentNullException.ThrowIfNull(scriptEvent);
        var before = _lines.Count;
        var letGo = new List<int>();
        released = letGo;
        switch (scriptEvent)
        {
            case ScriptEvent.Batch batch:
                var preview = batch.BatchIndex < Batches.Count ? Preview(Batches[batch.BatchIndex].Batch.Text) : string.Empty;
                foreach (var entry in batch.Entries)
                {
                    var line = new ScriptLine(KindOf(entry), batch.BatchIndex, preview, entry, batch.Elapsed);
                    if (line.SetIndex is { } set)
                    {
                        _lineOfSet[set] = _lines.Count;
                    }

                    _lines.Add(line);
                    if (line.Kind == ScriptLineKind.Rows)
                    {
                        Hold(line, letGo);
                    }
                }

                _nextBatch = Math.Max(_nextBatch, batch.BatchIndex + 1);
                if (batch.Transaction != TransactionState.Unknown)
                {
                    Transaction = batch.Transaction;
                }

                Lost |= batch.Lost;
                Elapsed += batch.Elapsed;
                break;
            case ScriptEvent.Finished finished:
                for (var index = _nextBatch; index < Batches.Count; index++)
                {
                    _lines.Add(new ScriptLine(
                        ScriptLineKind.NotRun, index, Preview(Batches[index].Batch.Text), null, TimeSpan.Zero));
                }

                _nextBatch = Batches.Count;
                Transaction = finished.Transaction;
                Lost |= finished.Lost;
                LossTold = finished.LossTold;
                IsFinished = true;
                break;
            default:
                break;
        }

        return before;
    }

    // The set a rows line points at, with the counts the core reported for it, for the grid and its status.
    public static RunResult Result(ScriptLine line, IReadOnlyList<ResultColumn> columns)
    {
        ArgumentNullException.ThrowIfNull(line);
        ArgumentNullException.ThrowIfNull(columns);
        if (line.Entry is not ScriptEntry.ResultSet set)
        {
            throw new ArgumentException("The line holds no result set.", nameof(line));
        }

        return new RunResult(set.SetIndex, columns)
        {
            Position = 1,
            Rows = set.Retained,
            TotalRows = set.TotalRows,
            Truncated = IsCut(set),
            StoppedOnServer = set.Truncation == Truncation.ServerStopped,
            SizeLimit = set.SizeLimit,
        };
    }

    // The driver's limit, or the run's own across the script, cut the set short of the rows the statement returned.
    public static bool IsCut(ScriptEntry.ResultSet set)
    {
        ArgumentNullException.ThrowIfNull(set);
        return set.Truncation != Truncation.Complete || set.RunLimit is not null || set.SizeLimit is not null;
    }

    // The first characters of a statement on one line, to tell the list's lines apart.
    public static string Preview(string sql)
    {
        ArgumentNullException.ThrowIfNull(sql);
        var line = string.Join(' ', sql.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        var info = new System.Globalization.StringInfo(line);
        return info.LengthInTextElements > PreviewLength
            ? info.SubstringByTextElements(0, PreviewLength) + "…"
            : line;
    }

    private void Hold(ScriptLine line, List<int> released)
    {
        _held.Enqueue(line);
        if (_kept == 0 || _held.Count <= _kept)
        {
            return;
        }

        var oldest = _held.Dequeue();
        oldest.Released = true;
        if (oldest.SetIndex is { } index)
        {
            released.Add(index);
        }
    }

    private static ScriptLineKind KindOf(ScriptEntry entry) => entry switch
    {
        ScriptEntry.ResultSet => ScriptLineKind.Rows,
        ScriptEntry.Command => ScriptLineKind.Command,
        ScriptEntry.Notice => ScriptLineKind.Notice,
        ScriptEntry.NoticeLimitReached => ScriptLineKind.NoticesCut,
        ScriptEntry.Failed => ScriptLineKind.Failed,
        ScriptEntry.TimedOut => ScriptLineKind.TimedOut,
        _ => ScriptLineKind.Cancelled,
    };
}
