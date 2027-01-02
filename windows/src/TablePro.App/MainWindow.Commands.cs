using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Views;
using TablePro.Editor.Model;
using TablePro.Interop;
using Windows.System;

namespace TablePro.App;

// The menu bar's commands and when each is on.
public sealed partial class MainWindow
{
    private TableAutoRefreshMenu? _autoRefreshMenu;

    private void UpdateCommands()
    {
        // A save the close waits for can still be stopped; nothing else starts until its questions are over.
        var running = Workspace?.ActiveTab;
        var workspace = Workspace is { EditingHeld: false } free ? free : null;
        var tab = workspace?.ActiveTab;
        var front = Rail.Content is WorkspaceView { EditingHeld: false } ? _front : null;
        MenuNewQueryTab.IsEnabled = workspace is not null;
        ShowTerminalCommands(workspace, tab);
        MenuCloseTab.IsEnabled = tab is not null;
        MenuReopenTab.IsEnabled = workspace?.CanReopenTab ?? false;
        MenuMoveTab.IsEnabled = workspace?.CanMoveActiveTab ?? false;
        MenuShowObjects.IsEnabled = workspace is not null;
        MenuShowObjects.IsChecked = workspace?.ObjectsVisible ?? true;
        SidebarToggleButton.IsEnabled = MenuShowObjects.IsEnabled;
        SidebarToggleButton.IsChecked = MenuShowObjects.IsChecked;
        SidebarToggleIcon.Glyph = MenuShowObjects.IsChecked ? "\uE89F" : "\uE8A0";
        MenuFilterObjects.IsEnabled = workspace is not null;
        MenuShowHistory.IsEnabled = workspace is not null;
        MenuShowHistory.IsChecked = workspace?.HistoryVisible ?? false;
        MenuShowSavedQueries.IsEnabled = workspace?.CanShowSavedQueries ?? false;
        MenuShowSavedQueries.IsChecked = workspace?.SavedQueriesVisible ?? false;
        MenuShowAssistant.IsEnabled = workspace?.CanShowAssistant ?? false;
        MenuShowAssistant.IsChecked = workspace?.AssistantVisible ?? false;
        MenuWrapText.IsEnabled = tab?.WrapsText is not null;
        MenuWrapText.IsChecked = tab?.WrapsText ?? false;
        var canAsk = workspace?.CanAskAssistant ?? false;
        MenuAiReview.IsEnabled = canAsk;
        MenuAiExplain.IsEnabled = canAsk;
        MenuAiOptimize.IsEnabled = canAsk;
        MenuExplainPlan.IsEnabled = workspace?.CanExplainPlan ?? false;
        MenuSaveQuery.IsEnabled = workspace?.CanSaveQuery ?? false;
        ShowEditTogether(tab as QueryTabView);
        MenuExportResults.IsEnabled = workspace?.CanExport ?? false;
        MenuShareResult.IsEnabled = workspace?.CanShareResult ?? false;
        MenuShareQuery.IsEnabled = workspace?.CanShareQuery ?? false;
        MenuRefresh.IsEnabled = workspace is not null;
        ShowAutoRefresh(tab as TableTabView);
        MenuEditConnection.IsEnabled = front?.ConnectionId is not null;
        MenuReconnect.IsEnabled = front is { State: ConnectionState.Connected or ConnectionState.Failed };
        MenuDisconnect.IsEnabled = front is not null;
        // A definition tab reads its text with Reload, not Run, and has nothing to stop.
        MenuRun.IsEnabled = tab is QueryTabView { IsRunning: false } or TableTabView { IsRunning: false };
        MenuRunStatement.IsEnabled = tab is QueryTabView { IsRunning: false };
        MenuFormatQuery.IsEnabled = tab?.Editor is { CanFormat: true };
        MenuStop.IsEnabled = running is QueryTabView { IsRunning: true } or TableTabView { IsRunning: true }
            or KeyTabView { IsRunning: true } or ProcessesTabView { IsRunning: true }
            or CompareTabView { IsRunning: true };
        var editor = tab?.Editor is not null;
        MenuSwitchDatabase.IsEnabled = workspace?.CanSwitchDatabase ?? false;
        MenuNewDatabase.IsEnabled = workspace?.CanCreateDatabase ?? false;
        MenuNewSchema.IsEnabled = workspace?.CanCreateSchema ?? false;
        MenuNewTable.IsEnabled = workspace?.CanCreateTable ?? false;
        MenuExportDatabase.IsEnabled = workspace?.CanExportDatabase ?? false;
        MenuImportSqlFile.IsEnabled = workspace?.CanImportSqlFile ?? false;
        MenuBackUpDatabase.IsEnabled = workspace?.CanBackUpDatabase ?? false;
        MenuRestoreDatabase.IsEnabled = workspace?.CanRestoreDatabase ?? false;
        MenuProcesses.IsEnabled = workspace?.CanShowProcesses ?? false;
        MenuERDiagram.IsEnabled = workspace is not null;
        MenuCompareSchema.IsEnabled = workspace?.CanCompareSchemas ?? false;
        MenuServerSettings.IsEnabled = workspace?.CanShowServerSettings ?? false;
        foreach (var item in new[] { MenuCut, MenuFind, MenuReplace })
        {
            item.IsEnabled = editor;
        }

        var findable = FindableResults(tab) is { CanFind: true };
        MenuFind.IsEnabled = editor || (findable && tab is { GridIsTarget: true });
        MenuHighlightRules.IsEnabled = findable;

        // A table tab has no editor, so its grid's row edits are all Undo and Redo reach there.
        MenuUndo.IsEnabled = editor || tab is { GridIsTarget: true, CanUndoEdit: true };
        MenuRedo.IsEnabled = editor || tab is { GridIsTarget: true, CanRedoEdit: true };
        var rows = tab?.GridRows;
        MenuPaste.IsEnabled = editor || rows is { CanPaste: true };
        MenuCopy.IsEnabled = tab is not null;
        MenuCopyWithHeaders.IsEnabled = tab?.Grid is not null;
        MenuCopyAsCsv.IsEnabled = rows?.CanCopyAs(CopyAs.Csv) == true;
        MenuCopyAsCsvWithHeaders.IsEnabled = rows?.CanCopyAs(CopyAs.CsvWithHeaders) == true;
        MenuCopyAsJson.IsEnabled = rows?.CanCopyAs(CopyAs.Json) == true;
        MenuCopyAsMarkdown.IsEnabled = rows?.CanCopyAs(CopyAs.Markdown) == true;
        MenuCopyAsInsert.IsEnabled = rows?.CanCopyAs(CopyAs.Insert) == true;
        MenuCopyAsInClause.IsEnabled = rows?.CanCopyAs(CopyAs.InClause) == true;
        MenuCopyAs.IsEnabled = rows is not null;
        MenuSelectAll.IsEnabled = tab is not null;
        // A table tab says what its page can do now, a query tab what its result can.
        var table = tab as TableTabView;
        var query = tab as QueryTabView;
        var newTable = tab as NewTableTabView;
        MenuFilterRows.IsEnabled = table is not null;
        // Truncate and Drop waiting for Save take the commands when the tab in front has nothing of its own.
        var pending = workspace is { CanChangePending: true };
        MenuSaveChanges.IsEnabled = table is { CanSave: true } || query is not null || newTable is { CanSave: true }
            || pending;
        MenuSaveAs.IsEnabled = query is not null;
        MenuDiscardChanges.IsEnabled = table is { CanDiscard: true } || query is { CanDiscardRows: true }
            || newTable is { CanDiscard: true } || pending;
        MenuPreviewSql.IsEnabled = table is { CanPreview: true } || query is { CanPreviewRows: true }
            || newTable is { CanPreview: true } || workspace is { HasPendingChanges: true };
        MenuAddRow.IsEnabled = table is { CanAddRow: true } || query is { CanAddRow: true };
        MenuDuplicateRow.IsEnabled = table is { CanChangeRows: true } || query is { CanChangeRows: true };
        MenuDeleteRows.IsEnabled = table is { CanChangeRows: true } || query is { CanChangeRows: true };
        ShowTerminalEditCommands(tab);
        _primary._sessionEnd?.Update();
    }

    private void OnNewConnection(object sender, RoutedEventArgs e) => NewConnection();

    private async void OnOpenFile(object sender, RoutedEventArgs e) => await OpenFileAsync();

    private async void OnImport(object sender, RoutedEventArgs e) => await ImportAsync();

    private async void OnImportFromApp(object sender, RoutedEventArgs e) => await ImportFromAppAsync();

    private async void OnExportConnections(object sender, RoutedEventArgs e) => await ExportConnectionsAsync();

    private void OnNewQueryTab(object sender, RoutedEventArgs e) => Workspace?.NewQueryTab();

    private void OnNewTerminalTab(object sender, RoutedEventArgs e) => Workspace?.NewTerminalTab();

    private async void OnOpenClient(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.OpenClientTerminalAsync().ConfigureAwait(true);
        }
    }

    private async void OnRunFile(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.RunFileAsync().ConfigureAwait(true);
        }
    }

    private async void OnOpenSshShell(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.OpenSshShellAsync().ConfigureAwait(true);
        }
    }

    private void OnCloseTab(object sender, RoutedEventArgs e) => Workspace?.CloseActiveTab();

    private void OnReopenTab(object sender, RoutedEventArgs e) => Workspace?.ReopenClosedTab();

    private void OnMoveTab(object sender, RoutedEventArgs e) => Workspace?.MoveActiveTabToNewWindow();

    private void OnShowSettings(object sender, RoutedEventArgs e) => ShowSettings();

    // Exit ends the app from any window; the primary saves every window as it closes.
    private async void OnExit(object sender, RoutedEventArgs e) => await _primary.RequestCloseAsync();

    private void OnReplace(object sender, RoutedEventArgs e) => RunEditorCommand(EditorCommand.Replace);

    private void OnSwitchDatabase(object sender, RoutedEventArgs e) => Workspace?.OpenDatabaseMenu();

    private async void OnNewDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.NewDatabaseAsync().ConfigureAwait(true);
        }
    }

    private async void OnNewSchema(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.NewSchemaAsync().ConfigureAwait(true);
        }
    }

    private void OnNewTable(object sender, RoutedEventArgs e) => Workspace?.NewTable();

    private async void OnExportDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ExportDatabaseAsync().ConfigureAwait(true);
        }
    }

    private async void OnImportSqlFile(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ImportSqlFileAsync().ConfigureAwait(true);
        }
    }

    private async void OnBackUpDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.BackUpDatabaseAsync().ConfigureAwait(true);
        }
    }

    private async void OnRestoreDatabase(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.RestoreDatabaseAsync().ConfigureAwait(true);
        }
    }

    private void OnProcesses(object sender, RoutedEventArgs e) => Workspace?.OpenProcesses();

    private void OnERDiagram(object sender, RoutedEventArgs e) => Workspace?.OpenDiagram(null);

    // Paid, as on the Mac.
    private async void OnCompareSchema(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace && await RequirePlanAsync(PlanFeatures.CompareSync).ConfigureAwait(true))
        {
            workspace.OpenCompare();
        }
    }

    private async void OnServerSettings(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ShowServerSettingsAsync().ConfigureAwait(true);
        }
    }

    // The command itself, not its key: under a preset the key may run something else (docs/decisions/0025).
    private void RunEditorCommand(EditorCommand command)
    {
        if (Workspace?.ActiveTab?.Editor is { } editor)
        {
            editor.Run(command);
            // Find and Replace put the keyboard in the find bar's box, which a focus on the editor would take back.
            if (command is not (EditorCommand.Find or EditorCommand.Replace))
            {
                editor.Focus(FocusState.Programmatic);
            }
        }
    }

    private void OnShowConnections(object sender, RoutedEventArgs e)
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.OnShowConnections(sender, e);
            return;
        }

        ShowHome();
        _home.FocusSearch();
    }

    private void OnToggleObjects(object sender, RoutedEventArgs e)
    {
        Workspace?.ToggleObjects();
        UpdateCommands();
    }

    private void OnFilterObjects(object sender, RoutedEventArgs e) => Workspace?.FocusFilter();

    private void OnToggleWrapText(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { WrapsText: { } wraps } tab)
        {
            tab.SetWrapsText(!wraps);
        }

        UpdateCommands();
    }

    private async void OnToggleHistory(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ToggleHistoryAsync();
        }

        UpdateCommands();
    }

    private async void OnToggleSavedQueries(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ToggleSavedQueriesAsync();
        }

        UpdateCommands();
    }

    private void OnToggleAssistant(object sender, RoutedEventArgs e)
    {
        Workspace?.ToggleAssistant();
        UpdateCommands();
    }

    private void OnAiReview(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Review);

    private void OnAiExplain(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Explain);

    private void OnAiOptimize(object sender, RoutedEventArgs e) => Workspace?.AskAssistant(AiAction.Optimize);

    private void OnExplainPlan(object sender, RoutedEventArgs e) => Workspace?.ExplainPlan();

    // Nobody without a vault that has live editing meets the command.
    private void ShowEditTogether(QueryTabView? query)
    {
        MenuEditTogether.Visibility = query is { CanEditTogether: true }
            || _workbench.TeamLibrary.HasLiveEditing ? Visibility.Visible : Visibility.Collapsed;
        MenuEditTogether.IsEnabled = query is { CanEditTogether: true };
        MenuEditTogether.IsChecked = query is { IsEditingTogether: true };
    }

    private void OnEditTogether(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is QueryTabView query)
        {
            // Before the menu closes, which would leave the keyboard on its title.
            query.FocusContent();
            query.ToggleEditTogether();
        }
    }

    private async void OnSaveQuery(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.SaveQueryAsync();
        }
    }

    private async void OnExportResults(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.ExportAsync();
        }
    }

    private void OnFilterRows(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is TableTabView table)
        {
            table.ToggleFilter();
            if (MenuPlaceIsGone)
            {
                table.FocusContent();
            }
        }
    }

    private async void OnHighlightRules(object sender, RoutedEventArgs e)
    {
        if (FindableResults(Workspace?.ActiveTab) is { } results)
        {
            await results.EditHighlightRulesAsync();
        }
    }

    // The rows a tab's Find and highlight rules reach: a query's result, or a table's rows while Data shows.
    private static ResultsPane? FindableResults(ITabContent? tab) => tab switch
    {
        QueryTabView query => query.FindableResults,
        TableTabView table => table.FindableResults,
        _ => null,
    };

    private void ShowAutoRefresh(TableTabView? table)
    {
        _autoRefreshMenu ??= new TableAutoRefreshMenu(
            MenuAutoRefresh.Items,
            interval => (Workspace?.ActiveTab as TableTabView)?.SetAutoRefreshInterval(interval));
        _autoRefreshMenu.Show(table?.AutoRefreshInterval, table?.AutoRefreshPause);
        MenuAutoRefresh.IsEnabled = table is not null;
    }

    private async void OnRefresh(object sender, RoutedEventArgs e)
    {
        if (Workspace is { } workspace)
        {
            await workspace.RefreshAsync();
        }
    }

    private async void OnEditConnection(object sender, RoutedEventArgs e)
    {
        if (_front is not null)
        {
            await EditAsync(_front);
        }
    }

    private async void OnReconnect(object sender, RoutedEventArgs e)
    {
        if (_front is { } open)
        {
            await ReconnectAsync(open);
        }
    }

    private async void OnDisconnect(object sender, RoutedEventArgs e)
    {
        if (_front is { } open)
        {
            await CloseConnectionAsync(open);
        }
    }

    private void OnRun(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Run();

    private void OnRunStatement(object sender, RoutedEventArgs e) => (Workspace?.ActiveTab as QueryTabView)?.RunStatement();

    private void OnStop(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Stop();

    private async void OnFormatQuery(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab?.Editor is { } editor)
        {
            editor.Focus(FocusState.Programmatic);
            await editor.FormatAsync().ConfigureAwait(true);
        }
    }

    // A table tab saves its pending changes, a query tab its .sql file, through Save As when it has none; otherwise the
    // window's Truncate and Drop that wait for Save.
    private async void OnSaveChanges(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanSave: true } table:
                await table.SaveAsync();
                break;
            case QueryTabView query:
                await query.SaveAsync();
                break;
            case NewTableTabView { CanSave: true } newTable:
                await newTable.SaveAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.SavePendingAsync();
                }

                break;
        }
    }

    private async void OnSaveAs(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is QueryTabView query)
        {
            await query.SaveAsAsync();
        }
    }

    private async void OnDiscardChanges(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanDiscard: true } table:
                await table.DiscardAsync();
                break;
            case QueryTabView { CanDiscardRows: true } query:
                await query.DiscardRowsAsync();
                break;
            case NewTableTabView { CanDiscard: true } newTable:
                await newTable.DiscardAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.DiscardPendingAsync();
                }

                break;
        }
    }

    private async void OnPreviewSql(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView { CanPreview: true } table:
                await table.PreviewAsync();
                break;
            case QueryTabView { CanPreviewRows: true } query:
                await query.PreviewRowsAsync();
                break;
            case NewTableTabView { CanPreview: true } newTable:
                await newTable.PreviewAsync();
                break;
            default:
                if (Workspace is { HasPendingChanges: true } workspace)
                {
                    await workspace.PreviewPendingAsync();
                }

                break;
        }
    }

    private void OnAddRow(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.AddRow();
                break;
            case QueryTabView query:
                query.AddRow();
                break;
            default:
                break;
        }
    }

    private void OnDuplicateRow(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.DuplicateRows();
                break;
            case QueryTabView query:
                query.DuplicateRows();
                break;
            default:
                break;
        }
    }

    private void OnDeleteRows(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TableTabView table:
                table.DeleteRows();
                break;
            case QueryTabView query:
                query.DeleteRows();
                break;
            default:
                break;
        }
    }

    private async void OnDocumentation(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(SettingsView.DocumentationUri);

    private async void OnReportIssue(object sender, RoutedEventArgs e) =>
        await Launcher.LaunchUriAsync(SettingsView.IssuesUri);

    private async void OnOpenSample(object sender, RoutedEventArgs e) => await OpenSampleAsync();

    private void OnSetupGuide(object sender, RoutedEventArgs e) => ShowSetupGuide();

    private void OnAbout(object sender, RoutedEventArgs e)
    {
        ShowSettings();
        _primary.Settings().ShowAbout();
    }
}
