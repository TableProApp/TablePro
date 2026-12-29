using Microsoft.UI.Input;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;
using Windows.ApplicationModel.DataTransfer;
using Windows.System;
using Windows.UI.Core;

namespace TablePro.App.Views;

// Moving saved queries between My Queries and the teams (docs/decisions/0064-moving-saved-queries.md): the commands, the
// drops, and what QueryMoveFlow asks and says.
public sealed partial class SavedQueriesPane : IQueryMoveView
{
    private QueryMoveFlow? _moves;
    private QueryMoveNotice? _moveNotice;
    private string _undoLabel = string.Empty;
    private string _redoLabel = string.Empty;
    private QueryMoveSelection? _dragging;

    // The move Details... is about.
    private QueryMoveStatus? _detailed;
    private readonly QueryChecks _checks = new();

    // Null while no team shows.
    private TeamLibraryModel? ShownLibrary =>
        _workbench is { TeamLibraryAvailable: true } workbench ? workbench.TeamLibrary : null;

    private QueryMoveRules Rules => ShownLibrary?.MoveRules ?? QueryMoveRules.None;

    // WinUI's TreeView picks several only by its check boxes, so Select turns them on, as in the connection list.
    private bool Selecting => QueryTree.SelectionMode == TreeViewSelectionMode.Multiple;

    private IReadOnlyList<QueryRow> Picked() => Selecting
        ? [.. QueryTree.SelectedItems.OfType<SavedQueryItem>().Select(item => item.Row)]
        : QueryTree.SelectedItem is SavedQueryItem { Row: var row } ? [row] : [];

    private QueryMoveSelection? PickedToMove() => QueryMoveSelection.Of(Picked(), Selecting ? _checks : null);

    // The names the context menu has for the same commands.
    private void NameCommands()
    {
        EditQueryCommand.Label = Strings.Get("MenuEdit");
        CopyToMineCommand.Label = Strings.Get("SavedQueryMenuCopyToMine");
        MoveQueriesCommand.Label = Strings.Get("SavedQueryMenuMoveTo");
        MoveStatusCommand.Label = Strings.Get("SavedQueryMenuMoveStatus");
        CancelMoveCommand.Label = Strings.Get("SavedQueryMenuCancelMove");
        _undoLabel = UndoMoveCommand.Label;
        _redoLabel = RedoMoveCommand.Label;
    }

    private void OnTreeSelectionChanged(TreeView sender, TreeViewSelectionChangedEventArgs args)
    {
        if (Selecting && !_rebuilding)
        {
            _checks.Change(
                [.. args.AddedItems.OfType<SavedQueryItem>().Select(item => item.Row)],
                [.. args.RemovedItems.OfType<SavedQueryItem>().Select(item => item.Row)]);
        }
    }

    private void ShowMoveCommands(bool shows)
    {
        PaneCommands.OverflowButtonVisibility =
            shows ? CommandBarOverflowButtonVisibility.Visible : CommandBarOverflowButtonVisibility.Collapsed;
        SelectQueriesButton.Visibility = shows ? Visibility.Visible : Visibility.Collapsed;
        QueryTree.CanDragItems = shows;
        if (!shows && Selecting)
        {
            SetSelecting(false);
        }

        ShowMoveBar();
    }

    private void OnSelectQueries(object sender, RoutedEventArgs e) => SetSelecting(SelectQueriesButton.IsChecked == true);

    private void SetSelecting(bool selecting)
    {
        SelectQueriesButton.IsChecked = selecting;
        QueryTree.SelectionMode = selecting ? TreeViewSelectionMode.Multiple : TreeViewSelectionMode.Single;
        _checks.Clear();
    }

    // Listed always and off when they can't run, so each is found in one place.
    private void OnCommandsOpening(object? sender, object e)
    {
        var picked = Picked();
        var selection = PickedToMove();
        var status = Rules.Status(selection);
        EditQueryCommand.IsEnabled = picked is [{ Kind: QueryRowKind.Query } row] && CanChange(row);
        CopyToMineCommand.IsEnabled = CanCopyToMine(selection);
        MoveQueriesCommand.IsEnabled = Rules.Requests(selection).Count > 0;
        MoveStatusCommand.IsEnabled = status?.NeedsPerson() == true;
        CancelMoveCommand.IsEnabled = status?.CanCancel() == true;
        ShowStep(UndoMoveCommand, _moves?.Undoable, "QueryMoveUndo", _undoLabel);
        ShowStep(RedoMoveCommand, _moves?.Redoable, "QueryMoveRedo", _redoLabel);
    }

    private void ShowStep(AppBarButton command, QueryPlace? place, string named, string none)
    {
        command.IsEnabled = place is not null && _moves is { IsUndoing: false };
        command.Label = place is { } to && ShownLibrary is { } library
            ? Strings.Format(named, QueryMoveText.Place(library, to))
            : none;
    }

    private bool CanCopyToMine(QueryMoveSelection? selection) => _store is not null && selection is { Place.IsMyQueries: false };

    private async void OnEditCommand(object sender, RoutedEventArgs e)
    {
        if (Picked() is [var row] && CanChange(row))
        {
            await EditAsync(row).ConfigureAwait(true);
        }
    }

    private async void OnCopyToMineCommand(object sender, RoutedEventArgs e)
    {
        if (PickedToMove() is { } selection)
        {
            await CopyToMineAsync(selection).ConfigureAwait(true);
        }
    }

    private void OnMoveCommandOpening(object sender, object e)
    {
        MoveCommandMenu.Items.Clear();
        foreach (var item in MoveTargets(PickedToMove()))
        {
            MoveCommandMenu.Items.Add(item);
        }
    }

    private async void OnMoveStatusCommand(object sender, RoutedEventArgs e)
    {
        if (Rules.Status(PickedToMove()) is { } move)
        {
            await ShowMoveStatusAsync(move).ConfigureAwait(true);
        }
    }

    private async void OnCancelMoveCommand(object sender, RoutedEventArgs e)
    {
        if (Rules.Status(PickedToMove()) is { } move)
        {
            await CancelMoveAsync(move).ConfigureAwait(true);
        }
    }

    private async void OnUndoMoveCommand(object sender, RoutedEventArgs e) => await StepAsync(undoes: true).ConfigureAwait(true);

    private async void OnRedoMoveCommand(object sender, RoutedEventArgs e) => await StepAsync(undoes: false).ConfigureAwait(true);

    // Whatever tab is in front, the keys belong to the pane while the focus is in it.
    private async void OnPaneKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key is not (VirtualKey.Z or VirtualKey.Y) || !IsDown(VirtualKey.Control) || IsDown(VirtualKey.Menu)
            || _moves is not { } moves)
        {
            return;
        }

        var undoes = e.Key == VirtualKey.Z && !IsDown(VirtualKey.Shift);
        if ((undoes ? moves.Undoable : moves.Redoable) is null)
        {
            return;
        }

        e.Handled = true;
        await StepAsync(undoes).ConfigureAwait(true);
    }

    private static bool IsDown(VirtualKey key) =>
        InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(CoreVirtualKeyStates.Down);

    // Own is set for a query of the person's own, which also goes to their folders.
    private void AddMoves(MenuFlyout menu, SavedQuery? own, QueryMoveSelection? selection)
    {
        var targets = MoveTargets(selection);
        if (own is not null || targets.Count > 0)
        {
            var move = new MenuFlyoutSubItem
            {
                Text = Strings.Get("SavedQueryMenuMoveTo"),
                Icon = new SymbolIcon(Symbol.MoveToFolder),
            };
            AutomationProperties.SetAutomationId(move, "SavedQueryMenuMoveTo");
            if (own is not null)
            {
                AddFolders(move, own);
                if (targets.Count > 0)
                {
                    move.Items.Add(new MenuFlyoutSeparator());
                }
            }

            foreach (var target in targets)
            {
                move.Items.Add(target);
            }

            menu.Items.Add(move);
        }

        if (selection is not null && CanCopyToMine(selection))
        {
            Add(menu, "SavedQueryMenuCopyToMine", Symbol.Copy, () => CopyToMineAsync(selection));
        }

        if (Rules.Status(selection) is not { } status)
        {
            return;
        }

        if (status.NeedsPerson())
        {
            Add(menu, "SavedQueryMenuMoveStatus", null, () => ShowMoveStatusAsync(status));
        }

        if (status.CanCancel())
        {
            Add(menu, "SavedQueryMenuCancelMove", null, () => CancelMoveAsync(status));
        }
    }

    // The place the query is in now is offered but cannot be picked.
    private void AddFolders(MenuFlyoutSubItem move, SavedQuery query)
    {
        var top = MenuItem("SavedQueryMenuTopLevel", null);
        top.IsEnabled = query.FolderId is not null;
        top.Click += async (_, _) => await MoveAsync(query, null).ConfigureAwait(true);
        move.Items.Add(top);
        foreach (var folder in SavedQueryTree.Folders(_list))
        {
            var item = new MenuFlyoutItem { Text = folder.Path, IsEnabled = folder.Id != query.FolderId };
            AutomationProperties.SetAutomationId(item, "SavedQueryMoveTo_" + folder.Id);
            var target = folder.Id;
            item.Click += async (_, _) => await MoveAsync(query, target).ConfigureAwait(true);
            move.Items.Add(item);
        }
    }

    // My Queries and the teams the picked rows can go to now.
    private List<MenuFlyoutItem> MoveTargets(QueryMoveSelection? selection)
    {
        List<MenuFlyoutItem> targets = [];
        if (ShownLibrary is not { } library)
        {
            return targets;
        }

        foreach (var request in library.MoveRules.Requests(selection))
        {
            var item = new MenuFlyoutItem { Text = QueryMoveText.Place(library, request.To) };
            AutomationProperties.SetAutomationId(item, "SavedQueryMoveTo_" + (request.To.TeamId ?? "MyQueries"));
            item.Click += async (_, _) => await MoveAsync(request).ConfigureAwait(true);
            targets.Add(item);
        }

        return targets;
    }

    private async Task MoveAsync(QueryMoveRequest request)
    {
        if (_moves is not { } moves)
        {
            return;
        }

        ClearFailure();
        if (request.ToFolder is { } folder)
        {
            _expanded.Add(new QueryRow(request.To, QueryRowKind.Folder, folder, string.Empty).RowId);
        }

        await moves.MoveAsync(request).ConfigureAwait(true);
        FocusShownTree();
    }

    private async Task StepAsync(bool undoes)
    {
        if (_moves is { } moves)
        {
            ClearFailure();
            await (undoes ? moves.UndoAsync() : moves.RedoAsync()).ConfigureAwait(true);
            FocusShownTree();
        }
    }

    private async Task CopyToMineAsync(QueryMoveSelection selection)
    {
        if (_moves is { } moves)
        {
            ClearFailure();
            await moves.CopyToMyQueriesAsync(selection).ConfigureAwait(true);
        }
    }

    private async Task CancelMoveAsync(QueryMoveStatus move)
    {
        if (_moves is { } moves)
        {
            ClearFailure();
            await moves.CancelAsync(move).ConfigureAwait(true);
            FocusShownTree();
        }
    }

    private async Task ShowMoveStatusAsync(QueryMoveStatus move)
    {
        if (_moves is not { } moves || _workbench is not { } workbench)
        {
            return;
        }

        ClearFailure();
        if (move.State is QueryMoveState.Differs)
        {
            await QueryMoveDialogs.ChooseAsync(this, workbench, moves, move).ConfigureAwait(true);
        }
        else
        {
            await moves.ShowStatusAsync(move).ConfigureAwait(true);
        }

        FocusShownTree();
    }

    // Where Ctrl+Z takes the move back. A pane that closed meanwhile takes no focus once it shows again.
    private void FocusShownTree()
    {
        if (IsLoaded)
        {
            FocusTree();
        }
    }

    private void ShowMoveBar()
    {
        _moveNotice = ShownLibrary?.Still(_moveNotice);
        if (ShownLibrary?.Moves.NeedingPerson is [var move, ..])
        {
            ShowMoveBar(QueryMoveText.Notice(move), string.Empty, InfoBarSeverity.Warning, move);
        }
        else if (_moveNotice is { } notice)
        {
            var (title, message) = QueryMoveText.Notice(notice);
            ShowMoveBar(title, message, InfoBarSeverity.Informational, null);
        }
        else
        {
            MoveBar.IsOpen = false;
            MoveBar.Visibility = Visibility.Collapsed;
        }
    }

    private void ShowMoveBar(string title, string message, InfoBarSeverity severity, QueryMoveStatus? move)
    {
        // A closed InfoBar keeps its margin, so the bar is collapsed while it is closed.
        MoveBar.Visibility = Visibility.Visible;
        MoveBar.Severity = severity;
        MoveBar.IsClosable = move is null;
        _detailed = move;
        if (move is null)
        {
            MoveBar.ActionButton = null;
        }
        else
        {
            // The same button for as long as it shows, since a new one takes the keyboard focus away.
            MoveBar.ActionButton ??= TeamButton("QueryMoveDetails", "QueryMoveDetails", ShowDetailsAsync);
        }

        if (MoveBar.IsOpen && MoveBar.Title == title && MoveBar.Message == message)
        {
            return;
        }

        MoveBar.Title = title;
        MoveBar.Message = message;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        MoveBar.IsOpen = false;
        MoveBar.IsOpen = true;
    }

    private Task ShowDetailsAsync() => _detailed is { } move ? ShowMoveStatusAsync(move) : Task.CompletedTask;

    private void OnMoveBarClosed(InfoBar sender, InfoBarClosedEventArgs args)
    {
        if (args.Reason == InfoBarCloseReason.CloseButton)
        {
            _moveNotice = null;
            ShowMoveBar();
        }
    }

    private void OnDragItemsStarting(TreeView sender, TreeViewDragItemsStartingEventArgs args)
    {
        var row = args.Items.OfType<SavedQueryItem>().FirstOrDefault()?.Row;
        var selection = row is null ? null
            : Picked().Any(each => each.RowId == row.RowId) ? PickedToMove()
            : QueryMoveSelection.Of([row]);
        if (selection is null || Rules.Requests(selection).Count == 0)
        {
            args.Cancel = true;
            return;
        }

        _dragging = selection;
        args.Data.RequestedOperation = DataPackageOperation.Move;
        args.Data.SetText(string.Join(Environment.NewLine, selection.Items.Select(item => item.Name)));
    }

    private void OnDragItemsCompleted(TreeView sender, TreeViewDragItemsCompletedEventArgs args) => _dragging = null;

    private void OnRowDragOver(object sender, DragEventArgs e)
    {
        e.Handled = true;
        if (ShownLibrary is not { } library || Dropped(sender) is not { } request)
        {
            e.AcceptedOperation = DataPackageOperation.None;
            return;
        }

        e.AcceptedOperation = DataPackageOperation.Move;
        e.DragUIOverride.Caption = Strings.Format("DropInto", QueryMoveText.Place(library, request.To));
        e.DragUIOverride.IsCaptionVisible = true;
        e.DragUIOverride.IsGlyphVisible = false;
    }

    private void OnRowDragLeave(object sender, DragEventArgs e) => e.Handled = true;

    private async void OnRowDrop(object sender, DragEventArgs e)
    {
        e.Handled = true;
        var request = Dropped(sender);
        _dragging = null;
        if (request is not null)
        {
            await MoveAsync(request).ConfigureAwait(true);
        }
    }

    private QueryMoveRequest? Dropped(object sender) =>
        sender is FrameworkElement { DataContext: SavedQueryItem { Row: var target } } ? Rules.Drop(_dragging, target, _rows) : null;

    Task<bool> IQueryMoveView.ConfirmMoveAsync(QueryMoveRequest request, bool createsKeys) => _workbench is { } workbench
        ? QueryMoveDialogs.ConfirmAsync(this, workbench, request, createsKeys)
        : Task.FromResult(false);

    Task IQueryMoveView.ShowRefusedAsync(IReadOnlyList<string> names, int count, IReadOnlyList<string> codes) =>
        QueryMoveDialogs.ShowRefusedAsync(this, names, count, codes);

    Task IQueryMoveView.ShowFailedAsync(QueryMoveStatus? move, string code)
    {
        ShowFailure(
            move is null ? Strings.Get("SavedQueriesChangeFailedTitle") : QueryMoveText.Notice(move),
            QueryMoveText.Code(code),
            closable: true);
        return Task.CompletedTask;
    }

    void IQueryMoveView.ShowNotice(QueryMoveNotice? notice)
    {
        _moveNotice = notice;
        ShowMoveBar();
    }

    Task IQueryMoveView.ShowStatusAsync(QueryMoveStatus move) => QueryMoveDialogs.ShowStatusAsync(this, move);

    Task<bool> IQueryMoveView.AskCancelAsync(QueryMoveStatus move, bool stops) => _workbench is { } workbench
        ? QueryMoveDialogs.AskCancelAsync(this, workbench, move, stops)
        : Task.FromResult(false);
}
