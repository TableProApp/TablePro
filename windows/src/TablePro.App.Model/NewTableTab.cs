using TablePro.Interop;

namespace TablePro.App.Model;

public interface INewTableTabView
{
    Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave);
}

// The designer on an empty draft. Once its save lands the workspace opens the table it created in its place.
public sealed class NewTableTab : IWorkspaceTab
{
    private readonly ITabSession _session;
    private readonly INewTableTabView _view;
    private readonly TabWork _work = new();
    private Task<TableDesign?>? _opening;
    private Task? _closing;

    public NewTableTab(ITabSession session, INewTableTabView view, string? schema, string title)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(title);
        _session = session;
        _view = view;
        Schema = schema;
        Title = title;
    }

    // The draft or its save changed, which the window's commands and close prompt read.
    public event EventHandler? StateChanged;

    public string? Schema { get; }

    public string Title { get; }

    public TabKind Kind => TabKind.NewTable;

    public bool IsRunning => Design is { IsSaving: true };

    public TransactionState Transaction => TransactionState.Idle;

    public bool HasUnsavedChanges => Design is { HasChanges: true, CreatedTable: null };

    public TableDesign? Design { get; private set; }

    public DesignReferences References => new(_session);

    public bool IsClosed => _work.IsClosed;

    // Opened once; a failure is the caller's to show, and the next call tries again.
    public async Task<TableDesign?> OpenAsync(ITableDesignView view)
    {
        ArgumentNullException.ThrowIfNull(view);
        if (Design is not null)
        {
            return Design;
        }

        var opening = _opening ??= OpenOnceAsync(view);
        try
        {
            return await opening.ConfigureAwait(true);
        }
        finally
        {
            _opening = null;
        }
    }

    public void NotifyChanged() => StateChanged?.Invoke(this, EventArgs.Empty);

    public async Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        if (Design is { } saving)
        {
            await saving.SettleAsync().ConfigureAwait(true);
        }

        if (!HasUnsavedChanges || Design is not { } design)
        {
            return true;
        }

        var answer = await _view.AskSaveBeforeCloseAsync(Title, offerSave).ConfigureAwait(true);
        return answer switch
        {
            SaveBeforeClose.Save when offerSave => await design.SaveAsync().ConfigureAwait(true),
            SaveBeforeClose.DontSave => true,
            _ => false,
        };
    }

    // A draft is not kept across a relaunch; Reopen Closed Tab brings back an empty one in the same schema.
    public SessionTab Snapshot() => new() { Kind = TabKind.NewTable, Title = Title, Schema = Schema };

    public SessionTab WithPendingWork(SessionTab snapshot) => snapshot;

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    private async Task<TableDesign?> OpenOnceAsync(ITableDesignView view)
    {
        TableDesign? opened = null;
        await _work.RunAsync(async token =>
            {
                opened = await TableDesign.OpenAsync(
                        cancel => _session.OpenTableDesignerAsync(null, Schema, cancel),
                        view,
                        token)
                    .ConfigureAwait(true);
            })
            .ConfigureAwait(true);
        if (_work.IsClosed)
        {
            opened?.Dispose();
            return null;
        }

        Design = opened;
        return Design;
    }

    private async Task CloseOnceAsync()
    {
        await _work.CloseAsync().ConfigureAwait(true);
        Design?.Dispose();
        Design = null;
        await _session.ReleaseAsync().ConfigureAwait(true);
    }
}
