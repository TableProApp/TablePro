using Microsoft.UI.Xaml;
using TablePro.App.Model;
using TablePro.App.Views;
using TablePro.Editor.Model;

namespace TablePro.App;

// Edit menu commands that go to the grid or the editor, whichever had the focus last.
public sealed partial class MainWindow
{
    // Undo and redo reach the grid's row edits when it, not the editor, had focus last; otherwise the SQL editor.
    private void OnUndo(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { GridIsTarget: true, CanUndoEdit: true } tab)
        {
            tab.UndoEdit();
            return;
        }

        RunEditorCommand(EditorCommand.Undo);
    }

    private void OnRedo(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is { GridIsTarget: true, CanRedoEdit: true } tab)
        {
            tab.RedoEdit();
            return;
        }

        RunEditorCommand(EditorCommand.Redo);
    }

    private void OnCut(object sender, RoutedEventArgs e) => Workspace?.ActiveTab?.Editor?.Cut();

    private async void OnCopy(object sender, RoutedEventArgs e)
    {
        switch (Workspace?.ActiveTab)
        {
            case TerminalTabView terminal:
                terminal.Copy();
                break;
            case { MessagesTarget: { } messages }:
                messages.CopySelectionToClipboard();
                break;
            case { GridIsTarget: true, Grid: { } grid }:
                await grid.CopySelectionAsync();
                break;
            case { Editor: { } editor }:
                editor.Copy();
                break;
            default:
                break;
        }
    }

    // A grid that takes rows gets them when it had focus last, or when the tab has no editor to paste text into.
    private async void OnPaste(object sender, RoutedEventArgs e)
    {
        var tab = Workspace?.ActiveTab;
        if (tab is TerminalTabView terminal)
        {
            await terminal.PasteAsync();
            return;
        }

        if (tab is { GridRows: { CanPaste: true } rows } && (tab.GridIsTarget || tab.Editor is null))
        {
            await rows.PasteAsync();
            return;
        }

        if (tab?.Editor is { } editor)
        {
            await editor.PasteAsync();
        }
    }

    // Copy with headers and Copy as are the grid's own, so they reach it wherever the keyboard is.
    private async void OnCopyWithHeaders(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab?.Grid is { } grid)
        {
            await grid.CopySelectionAsync(withHeaders: true);
        }
    }

    private async void OnCopyAsCsv(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Csv);

    private async void OnCopyAsCsvWithHeaders(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.CsvWithHeaders);

    private async void OnCopyAsJson(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Json);

    private async void OnCopyAsMarkdown(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Markdown);

    private async void OnCopyAsInsert(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.Insert);

    private async void OnCopyAsInClause(object sender, RoutedEventArgs e) => await CopyRowsAsAsync(CopyAs.InClause);

    private async Task CopyRowsAsAsync(CopyAs format)
    {
        if (Workspace?.ActiveTab?.GridRows is { } rows && rows.CanCopyAs(format))
        {
            await rows.CopyAsAsync(format);
        }
    }

    private void OnSelectAll(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is TerminalTabView terminal)
        {
            terminal.SelectAll();
            return;
        }

        if (Workspace?.ActiveTab?.MessagesTarget is { } messages)
        {
            messages.SelectAll();
            messages.Focus(FocusState.Programmatic);
            return;
        }

        if (Workspace?.ActiveTab is { GridIsTarget: true, Grid: { } grid })
        {
            grid.SelectAll();
            grid.Focus(FocusState.Programmatic);
            return;
        }

        RunEditorCommand(EditorCommand.SelectAll);
    }

    // Find reaches the grid's rows when the grid, not the editor, had focus last.
    private void OnFind(object sender, RoutedEventArgs e)
    {
        if (Workspace?.ActiveTab is TerminalTabView terminal)
        {
            terminal.OpenFind();
            return;
        }

        if (Workspace?.ActiveTab is { GridIsTarget: true } tab && FindableResults(tab) is { CanFind: true } results)
        {
            results.OpenFind();
            return;
        }

        RunEditorCommand(EditorCommand.Find);
    }
}
