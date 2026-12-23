using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Editor;
using TablePro.Interop;

namespace TablePro.App.Views;

// The designer on an empty draft, opened from New table... Once the table is created the workspace opens it in this
// tab's place (docs/decisions/0034-table-designer.md).
public sealed partial class NewTableTabView : UserControl, IPaneContent, INewTableTabView
{
    private readonly NewTableTab _model;
    private readonly TableDesignerView _designer;
    private readonly SessionShare<DatabaseSession> _share;
    private readonly ConnectionContext _connectionContext;

    internal NewTableTabView(SessionShare<DatabaseSession> share, ConnectionContext connectionContext, string? schema)
    {
        _share = share;
        _connectionContext = connectionContext;
        InitializeComponent();
        _model = new NewTableTab(new CoreTabSession(share), this, schema, Strings.Get("NewTableTabTitle"));
        _model.StateChanged += (_, _) => StateChanged?.Invoke(this, EventArgs.Empty);
        _designer = new TableDesignerView(() => DialogOwner ?? this);
        _designer.DesignChanged += (_, _) => _model.NotifyChanged();
        _designer.Saved += (_, _) =>
        {
            if (_model.Design?.CreatedTable is { } name)
            {
                Created?.Invoke(this, new TableName(_model.Schema, name));
            }
        };
        DesignerHost.Child = _designer;
    }

    public event EventHandler? StateChanged;

    public SessionShare<DatabaseSession>? Share => _share;

    public string ConnectionName => _connectionContext.Name;

    public string EngineId => _connectionContext.EngineId;

    public string? ConnectionColor => _connectionContext.Color;

    public string? ConnectionDatabase => _connectionContext.Database;

    // The table the save created, which the workspace opens in this tab's place.
    internal event EventHandler<TableName>? Created;

    internal event EventHandler? CreatedOnClose;

    public string Title => _model.Title;

    public TabKind Kind => _model.Kind;

    public bool IsRunning => _model.IsRunning;

    public TransactionState Transaction => _model.Transaction;

    public bool HasUnsavedChanges => _model.HasUnsavedChanges;

    public SqlEditor? Editor => null;

    public DataGridView? Grid => null;

    public bool? WrapsText => null;

    public bool GridIsTarget => false;

    public bool CanUndoEdit => false;

    public bool CanRedoEdit => false;

    public TextBox? MessagesTarget => _designer.TextTarget;

    internal string? Schema => _model.Schema;

    // The workspace that holds the tab, always in the tree while its window shows it, so a close can ask from it.
    internal FrameworkElement? DialogOwner { get; set; }

    internal bool CanSave => _model.Design is { CanSave: true };

    internal bool CanDiscard => _model.Design is { CanDiscard: true };

    internal bool CanPreview => _model.Design is { CanPreview: true };

    public void SetWrapsText(bool wraps)
    {
    }

    public void UndoEdit()
    {
    }

    public void RedoEdit()
    {
    }

    public void Run()
    {
    }

    public void Stop()
    {
    }

    public async void Load() => await OpenAsync().ConfigureAwait(true);

    public void FocusContent() => _designer.FocusContent();

    internal Task SaveAsync() => _designer.SaveAsync();

    internal Task DiscardAsync() => _designer.DiscardAsync();

    internal Task PreviewAsync() => _designer.PreviewAsync();

    public SessionTab Snapshot() => _model.Snapshot();

    public SessionTab WithPendingWork(SessionTab snapshot) => _model.WithPendingWork(snapshot);

    // A Save from the close question creates the table as the tab goes, so the tree reads it then.
    public async Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        var close = await _model.ConfirmCloseAsync(offerSave).ConfigureAwait(true);
        if (close && _model.Design?.CreatedTable is not null)
        {
            CreatedOnClose?.Invoke(this, EventArgs.Empty);
        }

        return close;
    }

    public Task CloseAsync() => _model.CloseAsync();

    Task<SaveBeforeClose> INewTableTabView.AskSaveBeforeCloseAsync(string tab, bool offerSave) =>
        RowEditDialogs.AskSaveBeforeCloseAsync(DialogOwner ?? this, tab, offerSave);

    private async Task OpenAsync()
    {
        ErrorBar.IsOpen = false;
        LoadingRing.IsActive = true;
        try
        {
            if (await _model.OpenAsync(_designer).ConfigureAwait(true) is { } design)
            {
                _designer.Attach(design, _model.References);
                ShowSection();
                _designer.FocusContent();
            }
        }
        catch (TableProException exception)
        {
            ErrorBar.Message = Strings.Error(exception.Error);
            ErrorBar.IsOpen = true;
        }
        catch (Exception exception) when (exception is ObjectDisposedException or OperationCanceledException)
        {
            // The tab closed, or its window let go of the session, while the designer opened.
        }
        finally
        {
            LoadingRing.IsActive = false;
        }
    }

    private void ShowSection()
    {
        var item = Sections.SelectedItem;
        _designer.ShowSection(
            ReferenceEquals(item, IndexesItem) ? TableDesignerView.Section.Indexes
            : ReferenceEquals(item, ForeignKeysItem) ? TableDesignerView.Section.ForeignKeys
            : ReferenceEquals(item, SqlItem) ? TableDesignerView.Section.Sql
            : TableDesignerView.Section.Columns);
    }

    private void OnSectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args) => ShowSection();

    private async void OnRetry(object sender, RoutedEventArgs e) => await OpenAsync().ConfigureAwait(true);
}
