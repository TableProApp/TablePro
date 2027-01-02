using TablePro.Interop;

namespace TablePro.App.Model;

public abstract record ForeignKeyPickerEntry
{
    private ForeignKeyPickerEntry()
    {
    }

    // What a pick writes to the cell.
    public abstract CellEdit Edit { get; }

    // The term as typed, for a key the list does not show.
    public sealed record Typed(string Text, StorageClass Storage = StorageClass.Declared) : ForeignKeyPickerEntry
    {
        public override CellEdit Edit => new CellEdit.Stored(Text, Storage);
    }

    public sealed record Row(string Key, string? Label, bool IsCurrent, StorageClass Storage = StorageClass.Declared)
        : ForeignKeyPickerEntry
    {
        public override CellEdit Edit => new CellEdit.Stored(Key, Storage);
    }
}

public enum ForeignKeyPickerState
{
    Loading,
    Rows,
    NoMatches,
    // No column shown can match the term.
    NotSearchable,
    // Every row found has a key no text names exactly.
    AllLeftOut,
    Failed,
}

// The rows a foreign key's cell can take its value from: the search, the selection and the columns shown beside each
// key. No WinUI, so the tests run anywhere. The rules are macOS's ForeignKeyPickerView's.
public sealed class ForeignKeyPicker : IDisposable
{
    public const string MissingKeyColumn = "reference.missing_key_column";

    private readonly string? _current;
    private readonly Func<string, IReadOnlyList<string>?, CancellationToken, Task<ForeignKeyLookupResult>> _lookup;
    private readonly Action<IReadOnlyList<string>> _remember;

    // Null lets the core pick a likely name.
    private IReadOnlyList<string>? _labels;
    private Search _search = new();
    private bool _choosing;
    private bool _disposed;

    // current is the cell's own value, null for NULL.
    public ForeignKeyPicker(
        ForeignKeyTarget target,
        string? current,
        IReadOnlyList<string>? labels,
        Func<string, IReadOnlyList<string>?, CancellationToken, Task<ForeignKeyLookupResult>> lookup,
        Action<IReadOnlyList<string>> remember)
    {
        ArgumentNullException.ThrowIfNull(target);
        ArgumentNullException.ThrowIfNull(lookup);
        ArgumentNullException.ThrowIfNull(remember);
        Target = target;
        _current = current;
        _labels = labels;
        _lookup = lookup;
        _remember = remember;
    }

    // The entries, the state or the columns changed; the selection is then new too.
    public event EventHandler? Changed;

    public event EventHandler? SelectionChanged;

    public TimeSpan Debounce { get; init; } = TimeSpan.FromMilliseconds(200);

    public ForeignKeyTarget Target { get; }

    public string SearchText { get; private set; } = string.Empty;

    public ForeignKeyPickerState State { get; private set; } = ForeignKeyPickerState.Loading;

    // Rows of the last search stay listed while the next one runs, but none of them is selected.
    public bool IsLoading { get; private set; } = true;

    public IReadOnlyList<ForeignKeyPickerEntry> Entries { get; private set; } = [];

    public int SelectedIndex { get; private set; } = -1;

    public IReadOnlyList<ForeignKeyLookupColumn> Columns { get; private set; } = [];

    public IReadOnlyList<string> ShownLabels { get; private set; } = [];

    public int RowCount { get; private set; }

    public bool HasMore { get; private set; }

    // Rows found but not listed, since no text names their key exactly.
    public int LeftOut { get; private set; }

    // Null as well for a search that was stopped rather than refused.
    public CoreError? Failure { get; private set; }

    // A column shown can be what the server refuses or is slow to read; the keys are needed either way.
    public bool OffersKeysOnly =>
        State == ForeignKeyPickerState.Failed && _labels is not { Count: 0 } && Failure?.Code != MissingKeyColumn;

    public Task Start() => Begin(debounced: false);

    public void SetSearchText(string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (!string.Equals(text, SearchText, StringComparison.Ordinal))
        {
            SearchText = text;
            _ = Begin(debounced: true);
        }
    }

    public Task RetryAsync() => Begin(debounced: false);

    // For this picker alone, since a server that was busy once should not hide the names for good.
    public Task ShowOnlyKeysOnceAsync()
    {
        _labels = [];
        return Begin(debounced: false);
    }

    public Task ShowOnlyKeysAsync() => ChooseLabels([]);

    // Starts from the columns on screen, so the first tick adds to the name picked by itself.
    public Task ToggleLabelAsync(string column)
    {
        ArgumentNullException.ThrowIfNull(column);
        var names = ShownLabels.Contains(column, StringComparer.Ordinal)
            ? ShownLabels.Where(name => name != column).ToHashSet(StringComparer.Ordinal)
            : ShownLabels.Append(column).ToHashSet(StringComparer.Ordinal);
        return ChooseLabels([.. Columns.Select(shown => shown.Name).Where(names.Contains)]);
    }

    public void MoveSelection(int by)
    {
        if (IsLoading || Entries.Count == 0)
        {
            return;
        }

        SelectedIndex = SelectedIndex < 0
            ? by > 0 ? 0 : Entries.Count - 1
            : Math.Clamp(SelectedIndex + by, 0, Entries.Count - 1);
        SelectionChanged?.Invoke(this, EventArgs.Empty);
    }

    // A row the list itself selected, by its own arrow keys.
    public void Select(int index)
    {
        if (!IsLoading && index >= 0 && index < Entries.Count)
        {
            SelectedIndex = index;
        }
    }

    // What Enter writes, once the search for the text on screen has answered; null writes nothing. Typing on or closing
    // the picker meanwhile takes the Enter back.
    public async Task<CellEdit?> ChooseAsync()
    {
        if (_choosing)
        {
            return null;
        }

        _choosing = true;
        try
        {
            var search = _search;
            search.Hurry();
            await search.Ended.ConfigureAwait(true);
            return !_disposed && ReferenceEquals(search, _search) && SelectedIndex >= 0
                ? Entries[SelectedIndex].Edit
                : null;
        }
        finally
        {
            _choosing = false;
        }
    }

    public void Dispose()
    {
        _disposed = true;
        _search.Dispose();
    }

    private Task ChooseLabels(IReadOnlyList<string> labels)
    {
        _labels = labels;
        _remember(labels);
        return Begin(debounced: false);
    }

    private Task Begin(bool debounced)
    {
        if (_disposed)
        {
            return Task.CompletedTask;
        }

        _search.Dispose();
        var search = new Search();
        _search = search;
        IsLoading = true;
        Failure = null;
        // A selection belongs to the rows it was made in, so Enter cannot write a row of an earlier search.
        SelectedIndex = -1;
        if (Entries.Count == 0)
        {
            State = ForeignKeyPickerState.Loading;
        }

        Changed?.Invoke(this, EventArgs.Empty);
        search.Ended = RunAsync(search, debounced);
        return search.Ended;
    }

    private async Task RunAsync(Search search, bool debounced)
    {
        ForeignKeyLookupResult? found = null;
        CoreError? failure = null;
        try
        {
            if (debounced)
            {
                await search.WaitAsync(Debounce).ConfigureAwait(true);
            }

            search.Token.ThrowIfCancellationRequested();
            found = await _lookup(SearchText, _labels, search.Token).ConfigureAwait(true);
        }
        catch (Exception exception) when (exception is OperationCanceledException or ObjectDisposedException)
        {
        }
        catch (TableProException exception)
        {
            failure = exception.Error;
        }

        if (_disposed || !ReferenceEquals(search, _search))
        {
            return;
        }

        IsLoading = false;
        Failure = failure;
        Show(found);
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private void Show(ForeignKeyLookupResult? found)
    {
        var term = SearchText.Trim();
        Entries = found is null ? [] : List(found, term);
        RowCount = found?.Rows.Count ?? 0;
        HasMore = found?.HasMore == true;
        LeftOut = found?.LeftOut ?? 0;
        // After a failure the menu keeps the columns, so a column that made it fail can be taken off there.
        if (found is not null)
        {
            Columns = found.Columns;
            ShownLabels = found.ShownLabels;
        }

        State = found switch
        {
            null => ForeignKeyPickerState.Failed,
            _ when Entries.Count > 0 => ForeignKeyPickerState.Rows,
            { TermSearched: false } => ForeignKeyPickerState.NotSearchable,
            { LeftOut: > 0 } => ForeignKeyPickerState.AllLeftOut,
            _ => ForeignKeyPickerState.NoMatches,
        };
        SelectedIndex = SelectionFor(term, found?.KeyChecked == true);
    }

    private List<ForeignKeyPickerEntry> List(ForeignKeyLookupResult found, string term)
    {
        List<ForeignKeyPickerEntry> entries =
        [
            .. found.Rows.Select(row =>
                new ForeignKeyPickerEntry.Row(row.Key, Joined(row.Labels), row.Key == _current, row.Storage)),
        ];
        if (term.Length > 0 && found.AcceptsTypedKey && found.Rows.All(row => row.Key != term))
        {
            entries.Insert(0, new ForeignKeyPickerEntry.Typed(term, found.TypedKeyStorage));
        }

        return entries;
    }

    // With nothing typed, only the cell's own row: Enter on a picker just opened must not write its first row.
    private int SelectionFor(string term, bool keyChecked)
    {
        if (Entries.Count == 0)
        {
            return -1;
        }

        if (term.Length == 0)
        {
            return IndexOf(row => row.IsCurrent);
        }

        var named = IndexOf(row => row.Key == term);
        // The typed key may be a row that is not listed, and the first one would be another key.
        if (named >= 0 || (!keyChecked && Entries[0] is ForeignKeyPickerEntry.Typed))
        {
            return Math.Max(named, 0);
        }

        // A row found goes before the term as typed: MySQL and SQL Server match "vn" to VN but would store it as vn.
        Func<ForeignKeyPickerEntry.Row, bool>[] wanted =
        [
            row => string.Equals(row.Key, term, StringComparison.OrdinalIgnoreCase),
            _ => true,
        ];
        return wanted.Select(IndexOf).FirstOrDefault(index => index >= 0, 0);
    }

    private int IndexOf(Func<ForeignKeyPickerEntry.Row, bool> wanted)
    {
        for (var index = 0; index < Entries.Count; index++)
        {
            if (Entries[index] is ForeignKeyPickerEntry.Row row && wanted(row))
            {
                return index;
            }
        }

        return -1;
    }

    private static string? Joined(IReadOnlyList<string?> labels)
    {
        var shown = labels.Where(label => !string.IsNullOrEmpty(label)).ToList();
        return shown.Count == 0 ? null : string.Join(", ", shown);
    }

    // Disposing one cancels it, and may come twice.
    private sealed class Search : IDisposable
    {
        private readonly CancellationTokenSource _cancel = new();
        private readonly TaskCompletionSource _hurry = new(TaskCreationOptions.RunContinuationsAsynchronously);
        private bool _ended;

        public Search() => Token = _cancel.Token;

        // Kept, since a source gives none once it is disposed.
        public CancellationToken Token { get; }

        public Task Ended { get; set; } = Task.CompletedTask;

        public void Hurry() => _hurry.TrySetResult();

        public void Dispose()
        {
            if (!_ended)
            {
                _ended = true;
                _cancel.Cancel();
                _cancel.Dispose();
            }
        }

        public async Task WaitAsync(TimeSpan debounce) =>
            await Task.WhenAny(Task.Delay(debounce, Token), _hurry.Task).ConfigureAwait(true);
    }
}
