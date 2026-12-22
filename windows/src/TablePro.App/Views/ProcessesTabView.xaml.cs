using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.DataGrid.Model;
using TablePro.Editor;
using TablePro.Interop;

namespace TablePro.App.Views;

// The server's sessions, read again on a timer while the tab shows; the reads and the actions are ProcessesTab's.
public sealed partial class ProcessesTabView : UserControl, IPaneContent, IProcessesTabView
{
    // Seconds between two reads, 0 for none, as the macOS dashboard offers them.
    private static readonly int[] Intervals = [0, 2, 5, 10, 30];

    private readonly ProcessesTab _model;
    private readonly SessionShare<DatabaseSession> _share;
    private readonly ConnectionContext _connectionContext;
    private readonly string _connection;
    private readonly DispatcherQueueTimer _timer;
    private IReadOnlyList<ProcessColumn> _columns = [];
    private int _interval = 5;
    private bool _loaded;

    // The grid moves its own selection while new rows go in, which picks no session.
    private bool _showing;
    private bool _readFailed;

    // What the Edit menu acts on: the part of the tab that had the focus last.
    private TargetPart _target;

    internal ProcessesTabView(SessionShare<DatabaseSession> share, ConnectionContext connectionContext)
    {
        _share = share;
        _connectionContext = connectionContext;
        InitializeComponent();
        _connection = share.Session.Name;
        Title = Strings.Get("ProcessesTitle");
        _model = new ProcessesTab(new CoreTabSession(share), this, new CoreServerProcesses(share.Session), Title);
        _model.StateChanged += (_, _) => StateChanged?.Invoke(this, EventArgs.Empty);
        _model.CommandsChanged += (_, _) => UpdateCommands();
        _timer = DispatcherQueue.CreateTimer();
        _timer.Tick += async (_, _) => await TickAsync().ConfigureAwait(true);
        CancelButton.Visibility = share.Session.ServerProcessActions().Contains(ProcessAction.Cancel)
            ? Visibility.Visible
            : Visibility.Collapsed;
        ProcessesGrid.SizeColumnsToContent = true;
        ProcessesGrid.SortRequested += (_, sort) => SortBy(sort);
        ProcessesGrid.SelectedCellsChanged += (_, _) => PickRow();
        ProcessesGrid.GotFocus += (_, _) =>
        {
            _target = TargetPart.Grid;
            // The focus the app gives the grid picks no session, or Terminate is ready before anyone chose one.
            if (!_picked && ProcessesGrid.FocusState != FocusState.Programmatic)
            {
                PickRow();
            }
        };
        QueryText.GotFocus += (_, _) => _target = TargetPart.Query;
        NoticeBar.Closed += OnBarClosed;
        FailureBar.Closed += OnBarClosed;
        DisplaySettings.Follow(ProcessesGrid);
        AddIntervals();
        Loaded += OnShown;
        // A tab put in another host can hear the old host's Unloaded after the new one's Loaded.
        Unloaded += (_, _) =>
        {
            if (!IsLoaded)
            {
                _timer.Stop();
            }
        };
    }

    // A session that ended takes the pick with it, and the focus coming back picks no other in its place.
    private bool _picked;

    private enum TargetPart
    {
        None,
        Grid,
        Query,
    }

    public event EventHandler? StateChanged;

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

    public DataGridView? Grid => ProcessesGrid;

    public bool? WrapsText => null;

    public void SetWrapsText(bool wraps)
    {
    }

    public bool GridIsTarget => _target == TargetPart.Grid && ProcessesGrid.Visibility == Visibility.Visible;

    public bool CanUndoEdit => false;

    public bool CanRedoEdit => false;

    public void UndoEdit()
    {
    }

    public void RedoEdit()
    {
    }

    public TextBox? MessagesTarget =>
        _target == TargetPart.Query && QueryText.Visibility == Visibility.Visible ? QueryText : null;

    public async void Load() => await _model.LoadAsync().ConfigureAwait(true);

    public void Run()
    {
    }

    public void Stop() => _model.Stop();

    public void FocusContent()
    {
        if (ProcessesGrid.Visibility == Visibility.Visible)
        {
            ProcessesGrid.Focus(FocusState.Programmatic);
        }
        else
        {
            RefreshButton.Focus(FocusState.Programmatic);
        }
    }

    public SessionTab Snapshot() => _model.Snapshot();

    public SessionTab WithPendingWork(SessionTab snapshot) => _model.WithPendingWork(snapshot);

    public Task<bool> ConfirmCloseAsync(bool offerSave) => _model.ConfirmCloseAsync(offerSave);

    public Task CloseAsync()
    {
        _timer.Stop();
        return _model.CloseAsync();
    }

    void IProcessesTabView.ShowReading()
    {
        StatusText.Text = Strings.Get("ProcessesStatusReading");
        LoadingRing.IsActive = !_loaded;
    }

    void IProcessesTabView.ShowList(bool automatic)
    {
        _readFailed = false;
        Hide(FailureBar);
        if (!automatic)
        {
            Hide(NoticeBar);
        }

        _loaded = true;
        LoadingRing.IsActive = false;
        ShowRows();
        var empty = _model.Rows.Count == 0;
        EmptyPanel.Visibility = empty ? Visibility.Visible : Visibility.Collapsed;
        ProcessesGrid.Visibility = empty ? Visibility.Collapsed : Visibility.Visible;
        QueryText.Visibility = !empty && _columns.Contains(ProcessColumn.Query) ? Visibility.Visible : Visibility.Collapsed;
        StatusText.Text = Strings.Sentences(
            Strings.Plural("ProcessesStatusCount", _model.Rows.Count, _model.Rows.Count),
            _model.IsReadOnly ? Strings.Get("ProcessesStatusReadOnly") : null);
    }

    void IProcessesTabView.ShowFailure(CoreError failure, bool automatic)
    {
        LoadingRing.IsActive = false;
        var message = Strings.Error(failure);
        // On the timer the same failure stays up as it is, or a screen reader would say it every few seconds.
        if (!automatic || !_readFailed || !string.Equals(FailureBar.Message, message, StringComparison.Ordinal))
        {
            Show(FailureBar, InfoBarSeverity.Error, Strings.Get("ProcessesReadFailed"), message);
            _readFailed = true;
        }

        StatusText.Text = Strings.Get("ProcessesStatusFailed");
    }

    void IProcessesTabView.ShowStopped()
    {
        LoadingRing.IsActive = false;
        StatusText.Text = Strings.Get("ProcessesStatusStopped");
    }

    async Task<bool> IProcessesTabView.ConfirmAsync(
        ProcessAction action,
        ServerProcessInfo process,
        string statement,
        CancellationToken cancellationToken)
    {
        var terminates = action == ProcessAction.Terminate;
        IReadOnlyList<PlannedStatement> statements = [new PlannedStatement(statement, [])];
        var content = new StackPanel { Spacing = 12 };
        content.Children.Add(Line(Strings.Sentences(
            terminates ? Strings.Get("ProcessesTerminateMessage") : null,
            Strings.Format("SaveReviewRunsOn", _connection))));
        if (Who(process) is { Length: > 0 } who)
        {
            content.Children.Add(Line(who));
        }

        content.Children.Add(RowEditDialogs.StatementsBlock(statements, "ProcessesQuestionStatement"));
        var dialog = new ContentDialog
        {
            RequestedTheme = ActualTheme,
            Title = Strings.Format(terminates ? "ProcessesTerminateTitle" : "ProcessesCancelTitle", process.Id),
            Content = new ScrollViewer { Content = content, MaxHeight = 480 },
            PrimaryButtonText = Strings.Get(terminates ? "ProcessesTerminateAction" : "ProcessesCancelAction"),
            CloseButtonText = Strings.Get(terminates ? "Cancel" : "ProcessesCancelKeep"),
            DefaultButton = ContentDialogButton.Close,
        };
        AutomationProperties.SetAutomationId(dialog, "ProcessesQuestion");
        using var gone = cancellationToken.Register(dialog.Hide);
        return await WindowDialogs.ShowAsync(dialog, this, cancellationToken).ConfigureAwait(true)
            == ContentDialogResult.Primary;
    }

    void IProcessesTabView.ShowOutcome(ProcessAction action, ServerProcessInfo process, ProcessOutcome outcome)
    {
        var terminates = action == ProcessAction.Terminate;
        var failed = Strings.Format(terminates ? "ProcessesTerminateFailed" : "ProcessesCancelFailed", process.Id);
        switch (outcome)
        {
            case ProcessOutcome.Done:
                Show(
                    NoticeBar,
                    InfoBarSeverity.Success,
                    Strings.Format(terminates ? "ProcessesTerminateDone" : "ProcessesCancelDone", process.Id),
                    string.Empty);
                break;
            case ProcessOutcome.Changed:
                Show(
                    NoticeBar,
                    InfoBarSeverity.Warning,
                    failed,
                    Strings.Get(terminates ? "ProcessesTerminateChanged" : "ProcessesCancelChanged"));
                break;
            case ProcessOutcome.Failed { Error: var error }:
                Show(NoticeBar, InfoBarSeverity.Error, failed, Strings.Error(error));
                break;
            case ProcessOutcome.Unknown { Error: var error }:
                Show(
                    NoticeBar,
                    InfoBarSeverity.Warning,
                    Strings.Format("ProcessesUnknown", process.Id),
                    Strings.Sentences(Strings.Error(error), Strings.Get("ProcessesUnknownMessage")));
                break;
        }
    }

    void IProcessesTabView.ShowEnding(ServerProcessInfo process) => Show(
        NoticeBar,
        InfoBarSeverity.Informational,
        Strings.Format("ProcessesEnding", process.Id),
        Strings.Get("ProcessesEndingMessage"));

    private static TextBlock Line(string text) => new() { Text = text, TextWrapping = TextWrapping.Wrap };

    private static string Who(ServerProcessInfo process) =>
        Strings.List(new[] { process.User, process.Database, process.Client, process.Application }.OfType<string>());

    private static string Header(ProcessColumn column) => Strings.Get("ProcessesColumn" + column);

    private static string IntervalText(int seconds) =>
        seconds == 0 ? Strings.Get("ProcessesIntervalOff") : Strings.Plural("ProcessesInterval", seconds, seconds);

    private void ShowRows()
    {
        var data = new TextGridData([.. _model.Columns.Select(Header)], [.. _model.Rows.Select(_model.Cells)]);
        _showing = true;
        try
        {
            if (_columns.SequenceEqual(_model.Columns))
            {
                ProcessesGrid.ReplaceData(data, _model.SelectedRow < 0 ? null : _model.SelectedRow);
            }
            else
            {
                _columns = _model.Columns;
                ProcessesGrid.SetData(data);
            }
        }
        finally
        {
            _showing = false;
        }
    }

    private void SortBy(GridSort sort)
    {
        _model.Sort(sort.Direction == SortDirection.None || sort.Column < 0 || sort.Column >= _columns.Count
            ? null
            : new ProcessOrder(_columns[sort.Column], sort.Direction == SortDirection.Ascending));
        ShowRows();
        ProcessesGrid.Sort = sort;
    }

    // An action is on one session, so cells across several rows pick none.
    private void PickRow()
    {
        if (!_showing)
        {
            _picked = true;
            var range = ProcessesGrid.SelectionRange;
            _model.Select(range.RowCount == 1 ? range.FirstRow : -1);
        }
    }

    private void UpdateCommands()
    {
        CancelButton.IsEnabled = _model.CanAct(ProcessAction.Cancel);
        TerminateButton.IsEnabled = _model.CanAct(ProcessAction.Terminate);
        RefreshButton.IsEnabled = !_model.IsRunning;
        var query = _model.Selected?.Query ?? string.Empty;
        if (!string.Equals(QueryText.Text, query, StringComparison.Ordinal))
        {
            QueryText.Text = query;
        }
    }

    private void AddIntervals()
    {
        foreach (var seconds in Intervals)
        {
            var item = new RadioMenuFlyoutItem
            {
                Text = IntervalText(seconds),
                GroupName = "ProcessesInterval",
                IsChecked = seconds == _interval,
            };
            item.Click += (_, _) => SetInterval(seconds);
            IntervalMenu.Items.Add(item);
        }
    }

    private void SetInterval(int seconds)
    {
        _interval = seconds;
        StartTimer();
    }

    private void StartTimer()
    {
        _timer.Stop();
        if (_interval > 0)
        {
            _timer.Interval = TimeSpan.FromSeconds(_interval);
            _timer.Start();
        }
    }

    // Back in front, the list is as old as the tab was away.
    private async void OnShown(object sender, RoutedEventArgs e)
    {
        StartTimer();
        if (_loaded && _interval > 0)
        {
            await _model.TickAsync().ConfigureAwait(true);
        }
    }

    // A minimized window asks the server nothing.
    private Task TickAsync() => XamlRoot is { IsHostVisible: true } ? _model.TickAsync() : Task.CompletedTask;

    private static void Show(InfoBar bar, InfoBarSeverity severity, string title, string message)
    {
        // Closed first, so a second message in a row is announced as well.
        Hide(bar);
        bar.Severity = severity;
        bar.Title = title;
        bar.Message = message;
        bar.Visibility = Visibility.Visible;
        bar.IsOpen = true;
    }

    // A closed InfoBar keeps its margin, so it is collapsed as well.
    private static void Hide(InfoBar bar)
    {
        bar.IsOpen = false;
        bar.Visibility = Visibility.Collapsed;
    }

    private static void OnBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        sender.Visibility = sender.IsOpen ? Visibility.Visible : Visibility.Collapsed;

    private void OnGridContextRequested(UIElement sender, ContextRequestedEventArgs args)
    {
        args.Handled = true;
        if (ProcessesGrid.HeaderColumnOf(args.OriginalSource) >= 0)
        {
            return;
        }

        if (_model.Selected is null)
        {
            PickRow();
        }

        // The menu stays on the session as it was when it opened, whatever a refresh under it brings.
        var process = _model.Selected;
        var menu = new MenuFlyout();
        GridMenus.AddCopies(menu, ProcessesGrid, rows: null);
        menu.Items.Add(new MenuFlyoutSeparator());
        if (CancelButton.Visibility == Visibility.Visible)
        {
            menu.Items.Add(GridMenus.Item(
                "ProcessesCancelAction", _model.CanAct(ProcessAction.Cancel), () => Act(ProcessAction.Cancel, process), Symbol.Stop));
        }

        menu.Items.Add(GridMenus.Item(
            "ProcessesTerminateAction",
            _model.CanAct(ProcessAction.Terminate),
            () => Act(ProcessAction.Terminate, process),
            Symbol.Cancel));
        GridMenus.Show(menu, ProcessesGrid, args);
    }

    private async void Act(ProcessAction action, ServerProcessInfo? process)
    {
        if (process is not null)
        {
            await _model.ActAsync(action, process).ConfigureAwait(true);
        }
    }

    private void OnCancelQuery(object sender, RoutedEventArgs e) => Act(ProcessAction.Cancel, _model.Selected);

    private void OnTerminate(object sender, RoutedEventArgs e) => Act(ProcessAction.Terminate, _model.Selected);

    private void OnRefresh(object sender, RoutedEventArgs e) => Load();
}
