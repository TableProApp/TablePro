using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Editor;
using TablePro.Interop;

namespace TablePro.App.Views;

// A connection this one can be compared with.
internal sealed record CompareSource(string Name, SessionShare<DatabaseSession> Share);

// What makes this connection's tables like another open connection's. This one is always the target, so the script opens
// in an editor of the database it is for; nothing here runs it (docs/decisions/0069-compare-schemas-writes-a-script.md).
public sealed partial class CompareTabView : UserControl, IPaneContent, ICompareTabView, IDisposable
{
    private readonly CompareTab _model;
    private readonly SessionShare<DatabaseSession> _share;
    private readonly ConnectionContext _connectionContext;
    private readonly CancellationTokenSource _closed = new();
    private readonly string? _product;
    private List<CompareSource> _sources = [];
    private CompareSource? _source;
    private IReadOnlyList<SchemaEntry>? _sourceSchemas;
    private IReadOnlyList<SchemaEntry>? _targetSchemas;
    private IReadOnlyList<CompareRow> _rows = [];

    // Large text or a low window leaves the tables too little room, so the page scrolls instead.
    private const double LeastResultHeight = 280;

    // The boxes are filled in code, which is no choice of the person's.
    private bool _filling;
    private bool _showsStart;

    internal CompareTabView(SessionShare<DatabaseSession> share, ConnectionContext connectionContext)
    {
        _share = share;
        _connectionContext = connectionContext;
        InitializeComponent();
        Title = Strings.Get("CompareTitle");
        _model = new CompareTab(new CoreTabSession(share), this, Title);
        _model.StateChanged += (_, _) =>
        {
            ShowRunning();
            StateChanged?.Invoke(this, EventArgs.Empty);
        };
        _product = share.Session.Server?.Product;
        TargetText.Text = Described(connectionContext.Name, share.Session);
        var header = Strings.Get(share.Session.Layout == DatabaseLayout.AsSchemas ? "CompareDatabaseHeader" : "CompareSchemaHeader");
        SourceSchemaBox.Header = header;
        TargetSchemaBox.Header = header;
        AutomationProperties.SetName(SourceSchemaBox, Strings.Format("CompareSourceSchemaName", header));
        AutomationProperties.SetName(TargetSchemaBox, Strings.Format("CompareTargetSchemaName", header));
        SourceBox.PlaceholderText = Strings.Get("CompareNoSources");
        ShowStart();
    }

    public event EventHandler? StateChanged;

    // The script, for an editor tab of this connection in the database it is for.
    internal event EventHandler<ObjectSource>? OpenInEditorRequested;

    // The open connections, from the workspace that holds the tab.
    internal Func<IReadOnlyList<CompareSource>> Sources { get; set; } = static () => [];

    public SessionShare<DatabaseSession>? Share => _share;

    public string ConnectionName => _connectionContext.Name;

    public string EngineId => _connectionContext.EngineId;

    public string? ConnectionColor => _connectionContext.Color;

    public string? ConnectionDatabase => _connectionContext.Database;

    public string Title { get; }

    public TabKind Kind => _model.Kind;

    public bool IsRunning => _model.IsRunning;

    public TransactionState Transaction => _model.Transaction;

    public bool HasUnsavedChanges => _model.HasUnsavedChanges;

    public SqlEditor? Editor => null;

    public DataGridView? Grid => null;

    public bool? WrapsText => null;

    public void SetWrapsText(bool wraps)
    {
    }

    public bool GridIsTarget => false;

    public bool CanUndoEdit => false;

    public bool CanRedoEdit => false;

    public void UndoEdit()
    {
    }

    public void RedoEdit()
    {
    }

    public TextBox? MessagesTarget => null;

    public async void Load()
    {
        ListSources();
        await ReadTargetAsync().ConfigureAwait(true);
    }

    private async Task ReadTargetAsync()
    {
        _targetSchemas = await ReadSchemasAsync(_share).ConfigureAwait(true);
        if (_targetSchemas is null || _closed.IsCancellationRequested)
        {
            return;
        }

        Fill(TargetSchemaBox, _targetSchemas, null);
        // The connection itself is worth comparing with only where it has another schema.
        ListSources();
        UpdateCompare();
    }

    public void Run()
    {
    }

    public void Stop() => _model.Stop();

    public void FocusContent()
    {
        if (ResultPanel.Visibility == Visibility.Visible)
        {
            TableList.Focus(FocusState.Programmatic);
        }
        else
        {
            SourceBox.Focus(FocusState.Programmatic);
        }
    }

    public SessionTab Snapshot() => _model.Snapshot();

    public SessionTab WithPendingWork(SessionTab snapshot) => _model.WithPendingWork(snapshot);

    public Task<bool> ConfirmCloseAsync(bool offerSave) => _model.ConfirmCloseAsync(offerSave);

    public Task CloseAsync()
    {
        Dispose();
        return _model.CloseAsync();
    }

    public void Dispose()
    {
        if (!_closed.IsCancellationRequested)
        {
            _closed.Cancel();
            _closed.Dispose();
        }
    }

    void ICompareTabView.ShowReading()
    {
        Hide(MessageBar);
        ResultPanel.Visibility = Visibility.Collapsed;
        EmptyPanel.Visibility = Visibility.Collapsed;
        StatusText.Text = Strings.Get("CompareReading");
    }

    void ICompareTabView.ShowComparison(SchemaComparison comparison)
    {
        _rows = CompareRows.Of(comparison);
        var summary = CompareRows.Summarize(_rows);
        OpenScriptButton.IsEnabled = comparison.Script.Length > 0;
        ShowSameButton.IsEnabled = _rows.Any(row => row.IsSame);
        StatusText.Text = Strings.Plural("CompareFound", summary.Different, summary.Different);
        if (CompareText.Summary(summary, comparison) is { Length: > 0 } message)
        {
            Show(InfoBarSeverity.Warning, Strings.Get("CompareReadFirst"), message);
        }

        ShowRows();
    }

    void ICompareTabView.ShowStopped() => ShowEmpty("CompareStoppedTitle", "CompareStartText");

    void ICompareTabView.ShowFailure(CoreError failure)
    {
        ShowStart();
        var title = CompareRows.FailedSide(failure) switch
        {
            UnreadableSide.Source when _source is { } source => Strings.Format("CompareReadFailed", source.Name),
            UnreadableSide.Target => Strings.Format("CompareReadFailed", _connectionContext.Name),
            _ => Strings.Get("CompareFailed"),
        };
        Show(InfoBarSeverity.Error, title, Strings.Error(failure));
    }

    void ICompareTabView.ShowSourceClosed()
    {
        ListSources();
        ShowStart();
        ShowClosedSource();
    }

    private static string Described(string name, DatabaseSession session) =>
        CompareText.Server(session.Server) is { Length: > 0 } server ? $"{name} ({server})" : name;

    // Opening the list asks again: a connection may have opened since, and a list of schemas that failed gets another go.
    private async void OnSourcesOpened(object? sender, object e)
    {
        ListSources();
        if (_targetSchemas is null)
        {
            await ReadTargetAsync().ConfigureAwait(true);
        }

        if (_source is { } source && _sourceSchemas is null)
        {
            await ReadSourceAsync(source).ConfigureAwait(true);
        }
    }

    // A closed connection leaves the list, and the comparison with it.
    internal void ListSources()
    {
        var session = _share.Session;
        var sources = Sources()
            .Where(source => ReferenceEquals(source.Share.Session, session)
                ? _targetSchemas is { Count: > 1 }
                : source.Share.Session.EngineId == session.EngineId && source.Share.Session.Server?.Product == _product)
            .OrderBy(source => ReferenceEquals(source.Share.Session, session))
            .ToList();
        if (sources.SequenceEqual(_sources))
        {
            return;
        }

        _filling = true;
        try
        {
            _sources = sources;
            SourceBox.Items.Clear();
            foreach (var source in sources)
            {
                SourceBox.Items.Add(new ComboBoxItem { Content = Described(source.Name, source.Share.Session), Tag = source });
            }

            SourceBox.SelectedIndex = _source is { } chosen ? sources.IndexOf(chosen) : -1;
        }
        finally
        {
            _filling = false;
        }

        SourceBox.PlaceholderText = Strings.Get(sources.Count == 0 ? "CompareNoSources" : "CompareChooseSource");
        if (_showsStart)
        {
            ShowStart();
        }

        if (_source is not null && SourceBox.SelectedIndex < 0)
        {
            // Its connection closed.
            _source = null;
            _sourceSchemas = null;
            Fill(SourceSchemaBox, [], null);
            Forget();
            ShowClosedSource();
        }
    }

    private async void OnSourceChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_filling || (SourceBox.SelectedItem as ComboBoxItem)?.Tag is not CompareSource source)
        {
            return;
        }

        _source = source;
        _sourceSchemas = null;
        Fill(SourceSchemaBox, [], null);
        Forget();
        await ReadSourceAsync(source).ConfigureAwait(true);
    }

    private async Task ReadSourceAsync(CompareSource source)
    {
        var schemas = await ReadSchemasAsync(source.Share).ConfigureAwait(true);
        if (schemas is null || !ReferenceEquals(_source, source) || _closed.IsCancellationRequested)
        {
            return;
        }

        _sourceSchemas = schemas;
        Fill(SourceSchemaBox, schemas, IsOwn(source) ? Chosen(TargetSchemaBox) : null);
        UpdateCompare();
    }

    private void OnSchemaChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_filling)
        {
            Forget();
        }
    }

    private void OnIgnoreChanged(object sender, RoutedEventArgs e) => Forget();

    private async void OnCompare(object sender, RoutedEventArgs e)
    {
        ListSources();
        if (_source is not { } source)
        {
            return;
        }

        var (from, to) = (Named(SourceSchemaBox), Named(TargetSchemaBox));
        var options = new SchemaDiffOptions(
            IgnoreCase.IsChecked,
            IgnoreOrder.IsChecked,
            IgnoreComments.IsChecked,
            IgnoreCollation.IsChecked,
            IgnoreNextNumber.IsChecked);
        ClearResult();
        await _model.CompareAsync(async cancellationToken =>
        {
            // Its connection can close meanwhile; the session stays until the read is over.
            var held = source.Share.Hold();
            try
            {
                return await held.Session
                    .CompareSchemasAsync(_share.Session, from, to, options, cancellationToken)
                    .ConfigureAwait(true);
            }
            finally
            {
                await held.ReleaseAsync().ConfigureAwait(true);
            }
        }).ConfigureAwait(true);
    }

    private void OnStop(object sender, RoutedEventArgs e) => _model.Stop();

    private void OnShowSame(object sender, RoutedEventArgs e) => ShowRows();

    private void OnOpenScript(object sender, RoutedEventArgs e)
    {
        if (_model.Comparison is not { Script.Length: > 0 } comparison)
        {
            return;
        }

        var session = _share.Session;
        var database = session.Layout == DatabaseLayout.AsSchemas ? Chosen(TargetSchemaBox) : session.Database;
        var header = Strings.Get("CompareScriptHeader");
        OpenInEditorRequested?.Invoke(this, new ObjectSource($"-- {header}\n\n{comparison.Script}\n", database, OpensInEditor: true));
    }

    private void OnTableChanged(object sender, SelectionChangedEventArgs e)
    {
        DetailPanel.Children.Clear();
        if (TableList.SelectedItem is not CompareRowView { Row: var row })
        {
            return;
        }

        DetailPanel.Children.Add(Heading(row.Table.Name, AutomationHeadingLevel.Level2));
        AddLine(CompareText.Status(row));
        if (row.Refusal is { } refusal)
        {
            AddSection("CompareSectionRefused", [CompareText.Refusal(refusal)]);
        }

        AddSection("CompareSectionChanges", row.Steps.Count == 0 ? [] : row.Diff.Changes.Select(CompareText.Change));
        AddSection("CompareSectionLoses", row.Steps.SelectMany(step => step.Destructive).Select(DesignText.Destructive));
        AddSection("CompareSectionNotes", row.Diff.Notes.Select(CompareText.Note));
        if (row.Steps.Count > 0)
        {
            DetailPanel.Children.Add(Heading(Strings.Get("CompareSectionStatements"), AutomationHeadingLevel.Level3));
            var text = new TextBox
            {
                // First, or the box cuts the text at its first line break.
                AcceptsReturn = true,
                Text = string.Join("\n\n", row.Steps.Select(step => step.Script)),
                IsReadOnly = true,
                IsSpellCheckEnabled = false,
                TextWrapping = TextWrapping.Wrap,
                FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
            };
            AutomationProperties.SetAutomationId(text, "CompareStatements");
            AutomationProperties.SetName(text, Strings.Get("CompareSectionStatements"));
            DetailPanel.Children.Add(text);
        }
    }

    private async Task<IReadOnlyList<SchemaEntry>?> ReadSchemasAsync(SessionShare<DatabaseSession> share)
    {
        var held = share.Hold();
        try
        {
            var schemas = await held.Session.GetSchemasAsync(_closed.Token).ConfigureAwait(true);
            return [.. schemas.Where(schema => !schema.IsSystem)];
        }
        catch (OperationCanceledException)
        {
            return null;
        }
        catch (ObjectDisposedException)
        {
            if (!_closed.IsCancellationRequested)
            {
                ((ICompareTabView)this).ShowSourceClosed();
            }

            return null;
        }
        catch (TableProException exception)
        {
            if (!_closed.IsCancellationRequested)
            {
                Show(InfoBarSeverity.Error, Strings.Get("CompareSchemasFailed"), Strings.Error(exception.Error));
            }

            return null;
        }
        finally
        {
            await held.ReleaseAsync().ConfigureAwait(true);
        }
    }

    // One schema, or none on an engine without them, is no choice, so the box stays away.
    private void Fill(ComboBox box, IReadOnlyList<SchemaEntry> schemas, string? taken)
    {
        _filling = true;
        try
        {
            box.Items.Clear();
            foreach (var schema in schemas)
            {
                box.Items.Add(schema.Name);
            }

            box.SelectedItem = CompareRows.FirstChoice(schemas, taken)?.Name;
            box.Visibility = schemas.Count > 1 ? Visibility.Visible : Visibility.Collapsed;
        }
        finally
        {
            _filling = false;
        }
    }

    private static string? Chosen(ComboBox box) => box.SelectedItem as string;

    // A file's only schema goes unnamed, so the script names the tables as the person would.
    private string? Named(ComboBox box) =>
        _share.Session.Layout == DatabaseLayout.OneDatabase && box.Items.Count <= 1 ? null : Chosen(box);

    private bool IsOwn(CompareSource source) => ReferenceEquals(source.Share.Session, _share.Session);

    // What is on screen was made from other choices.
    private void Forget()
    {
        _model.Forget();
        ClearResult();
        ShowStart();
        UpdateCompare();
    }

    private void ClearResult()
    {
        _rows = [];
        TableList.Items.Clear();
        DetailPanel.Children.Clear();
        OpenScriptButton.IsEnabled = false;
        ShowSameButton.IsEnabled = false;
        Hide(MessageBar);
    }

    private void UpdateCompare() => CompareButton.IsEnabled =
        !_model.IsRunning
        && _source is { } source
        && _sourceSchemas is not null
        && _targetSchemas is not null
        && CompareRows.CanCompare(IsOwn(source), Chosen(SourceSchemaBox), Chosen(TargetSchemaBox));

    private void ShowRunning()
    {
        ReadingRing.IsActive = _model.IsRunning;
        StopButton.Visibility = _model.IsRunning ? Visibility.Visible : Visibility.Collapsed;
        UpdateCompare();
    }

    private void ShowRows()
    {
        TableList.Items.Clear();
        foreach (var row in _rows.Where(row => ShowSameButton.IsChecked == true || !row.IsSame))
        {
            TableList.Items.Add(new CompareRowView(row));
        }

        if (TableList.Items.Count == 0)
        {
            var status = StatusText.Text;
            ShowEmpty("CompareSameTitle", "CompareSameText");
            StatusText.Text = status;
            return;
        }

        EmptyPanel.Visibility = Visibility.Collapsed;
        ResultPanel.Visibility = Visibility.Visible;
        TableList.SelectedIndex = 0;
    }

    private void ShowStart()
    {
        ShowEmpty("CompareStartTitle", _sources.Count == 0 ? "CompareNoSourcesText" : "CompareStartText");
        _showsStart = true;
    }

    private void ShowClosedSource() =>
        Show(InfoBarSeverity.Warning, Strings.Get("CompareSourceClosed"), Strings.Get("CompareSourceClosedText"));

    private void OnPageSized(object sender, SizeChangedEventArgs e) =>
        ResultArea.Height = Math.Max(LeastResultHeight, PageScroll.ActualHeight - ChoicesPanel.ActualHeight);

    private void ShowEmpty(string title, string text)
    {
        _showsStart = false;
        EmptyTitle.Text = Strings.Get(title);
        EmptyText.Text = Strings.Get(text);
        EmptyPanel.Visibility = Visibility.Visible;
        ResultPanel.Visibility = Visibility.Collapsed;
        StatusText.Text = string.Empty;
    }

    private void AddSection(string title, IEnumerable<string> lines)
    {
        var shown = lines.Where(line => line.Length > 0).ToList();
        if (shown.Count == 0)
        {
            return;
        }

        DetailPanel.Children.Add(Heading(Strings.Get(title), AutomationHeadingLevel.Level3));
        foreach (var line in shown)
        {
            AddLine(line);
        }
    }

    private void AddLine(string text) => DetailPanel.Children.Add(
        new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true });

    private static TextBlock Heading(string text, AutomationHeadingLevel level)
    {
        var heading = new TextBlock
        {
            Text = text,
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["BodyStrongTextBlockStyle"],
        };
        AutomationProperties.SetHeadingLevel(heading, level);
        return heading;
    }

    private void Show(InfoBarSeverity severity, string title, string message)
    {
        // Closed first, so a second message in a row is announced as well.
        Hide(MessageBar);
        MessageBar.Severity = severity;
        MessageBar.Title = title;
        MessageBar.Message = message;
        MessageBar.Visibility = Visibility.Visible;
        MessageBar.IsOpen = true;
    }

    private static void Hide(InfoBar bar)
    {
        bar.IsOpen = false;
        bar.Visibility = Visibility.Collapsed;
    }
}
