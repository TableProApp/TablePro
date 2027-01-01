using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.DataGrid.Automation;
using TablePro.DataGrid.Model;
using TablePro.Graphics;
using Windows.System;

namespace TablePro.DataGrid;

// The grid opens the editor and shows the pending changes; the host checks, keeps and saves them.
public sealed partial class DataGridView
{
    private const int EditorMaxRows = 4;

    private TextBox? _editor;
    private ToolTip? _editorTip;
    private (int Row, int Column)? _edit;
    private string _editText = string.Empty;
    private string _newline = "\r";
    private int _editSession;
    private bool _committing;
    private bool _isEditable;
    private string _defaultText = HostStrings.Get("GridDefaultText");

    public bool IsEditable
    {
        get => _isEditable;
        set
        {
            _isEditable = value;
            if (!value)
            {
                CancelEdit();
            }
        }
    }

    public bool IsEditing => _edit is not null;

    // What a commit would send now, without one: null with no editor open or its text as it opened.
    public (int Row, int Column, string Text)? PendingEdit =>
        _editor is not null && _edit is { } edit && EditorText(_editor) is var text
        && !string.Equals(text, _editText, StringComparison.Ordinal)
            ? (edit.Row, edit.Column, text)
            : null;

    public string DefaultText
    {
        get => _defaultText;
        set
        {
            ArgumentNullException.ThrowIfNull(value);
            if (string.Equals(_defaultText, value, StringComparison.Ordinal))
            {
                return;
            }
            _defaultText = value;
            if (_painter is not null)
            {
                _painter.DefaultText = value;
                InvalidateRows();
            }
        }
    }

    public string EditedStatus { get; set; } = HostStrings.Get("GridEditedStatus");

    public string NewRowStatus { get; set; } = HostStrings.Get("GridNewRowStatus");

    public string DeletedStatus { get; set; } = HostStrings.Get("GridDeletedStatus");

    public event EventHandler<GridEditStartingEventArgs>? CellEditStarting;

    public event EventHandler<GridEditCommittingEventArgs>? CellEditCommitting;

    public event EventHandler? DeleteRequested;

    // The open editor's text changed, so what PendingEdit reads did too.
    public event EventHandler? PendingEditChanged;

    internal TextBox? Editor => _editor;

    private bool EditorFocused => _editor is not null && _editor.FocusState != FocusState.Unfocused;

    // Enter, F2 and a double-click, which the host may answer with an editor of its own.
    public void BeginEdit() => BeginEdit(inPlace: false);

    // The TextBox whatever the column holds, as Tab moving on opens it.
    public void BeginTextEdit() => BeginEdit(inPlace: true);

    private void BeginEdit(bool inPlace)
    {
        if (!IsEditable || (IsEditing && !Commit(EditorFocused)))
        {
            return;
        }
        var (row, column) = (FocusedRow, FocusedColumn);
        if (_cache is null || !Contains(row, column))
        {
            return;
        }
        CloseRefusal();
        var args = new GridEditStartingEventArgs(
            row, column, () => _cache?.ReadWhole(row, column) ?? string.Empty, inPlace);
        CellEditStarting?.Invoke(this, args);
        // A TextBox cannot hold NUL, so such a value would come back changed.
        if (args.Cancel || args.Text.Contains('\0', StringComparison.Ordinal) || IsEditing || !Contains(row, column))
        {
            return;
        }
        ScrollIntoView(row, column);
        OpenEditor(row, column, args.Text);
    }

    // True when no editor is open or the host took the text; false keeps the editor open with the host's Error.
    public bool CommitEdit() => Commit(EditorFocused);

    public void CancelEdit() => Cancel(EditorFocused);

    public void FocusCell(int row, int column) => SelectCell(row, column, extend: false);

    public void EditsChanged()
    {
        ClearCellTip();
        CloseRefusal();
        if (_data is null)
        {
            return;
        }
        if (_edit is { } open && !_committing && _data.RowCount != RowCount)
        {
            // The host's new rows have moved already, so a new row's index may name another one now.
            if (_edited is null || open.Row < _edited.Data.RowCount)
            {
                CommitOrCancel(EditorFocused);
            }
            else
            {
                Cancel(EditorFocused);
            }
        }
        _cache?.Dispose();
        _cache = NewCache(_data);
        var count = _data.RowCount;
        // An edit may change any row's lines, so every wrapped row measures again around the first row in view.
        (int Row, double Part)? anchor = _heights is null ? null : FirstRowAnchor();
        if (_heights is not null)
        {
            _heights = NewHeights(count);
        }
        if (count != RowCount)
        {
            var focus = (_selection.FocusRow, _selection.FocusColumn);
            if (count < RowCount)
            {
                // IndexList only grows. A new source, as SetData gives, takes the rows that went (trap 5).
                _rowsLayout.Forget();
                _frozenRowsLayout.Forget();
                _items = new IndexList(count);
                _rows.ItemsSource = _items;
                _frozenRows.ItemsSource = _items;
            }
            else
            {
                _items.Grow(count);
            }
            RowCount = count;
            _selection.Clamp(count, ColumnCount);
            _selectionVersion++;
            UpdateRowNumberWidth();
            UpdateExtent();
            // ScrollTo clamps to the ScrollViewer's extent, which follows the new height only after a layout pass.
            _scroller.UpdateLayout();
            UpdateSelectionBoxes();
            UpdateFocusBox();
            if (focus != (_selection.FocusRow, _selection.FocusColumn))
            {
                RaiseFocusChanged();
            }
        }
        if (_edit is { } edit && !Contains(edit.Row, edit.Column))
        {
            Cancel(EditorFocused);
        }
        _layoutVersion++;
        var moved = anchor is { } held && PlaceFirstRow(held);
        InvalidateRows();
        Follow(_viewX, _viewY);
        if (moved)
        {
            SyncScroller();
        }
        RaiseStatusChanges();
    }

    internal bool HandleEditorKey(VirtualKey key, bool control, bool shift)
    {
        if (_editor is null || _edit is not { } edit)
        {
            return false;
        }
        switch (key)
        {
            case VirtualKey.Escape:
                Cancel(refocus: true);
                return true;
            case VirtualKey.Enter when control || !_editor.AcceptsReturn:
                Commit(refocus: true);
                return true;
            // Ctrl+Tab is the window's, for the next tab, once the host takes the text. The window hears the key from the
            // editor, which closes after it, in a window with no other tab too.
            case VirtualKey.Tab when control:
                var session = _editSession;
                if (!Apply())
                {
                    return true;
                }
                DispatcherQueue.TryEnqueueUi(() =>
                {
                    if (session == _editSession && IsEditing)
                    {
                        Commit(EditorFocused);
                    }
                });
                return false;
            case VirtualKey.Tab:
                // As NSTableView moves a field editor on: the next cell in the row is edited.
                var next = edit.Column + (shift ? -1 : 1);
                if (Commit(refocus: true) && Contains(edit.Row, next))
                {
                    SelectCell(edit.Row, next, extend: false);
                    BeginEditAfterKey(inPlace: true);
                }
                return true;
            default:
                return false;
        }
    }

    // The key's character goes to whatever has focus once KeyDown returns, so the editor opens after it.
    private void BeginEditAfterKey(bool inPlace)
    {
        var data = _data;
        var cell = (FocusedRow, FocusedColumn);
        DispatcherQueue.TryEnqueueUi(() =>
        {
            if (!IsEditing && ReferenceEquals(data, _data) && cell == (FocusedRow, FocusedColumn))
            {
                BeginEdit(inPlace);
            }
        });
    }

    internal RowMark MarkOf(int row) => _edited?.GetRowMark(row) ?? RowMark.None;

    // Read from the edits, not the cells, so a peer off screen fetches nothing.
    internal string CellStatus(int row, int column)
    {
        if (!Contains(row, column))
        {
            return string.Empty;
        }
        var pending = _edited is null ? string.Empty : _edited.GetRowMark(row) switch
        {
            RowMark.Deleted => DeletedStatus,
            RowMark.Inserted => NewRowStatus,
            RowMark.Modified when _edited.IsCellEdited(row, column) => EditedStatus,
            _ => string.Empty,
        };
        return Join(pending, TintStatus(row, column));
    }

    // The TextBox shows its own menu for a request from inside it, which starts on a part of its template.
    public bool IsInEditor(object? source)
    {
        if (_editor is null)
        {
            return false;
        }
        for (var element = source as DependencyObject; element is not null; element = VisualTreeHelper.GetParent(element))
        {
            if (ReferenceEquals(element, _editor))
            {
                return true;
            }
        }
        return false;
    }

    internal UIElement? EditorIn(bool frozen) =>
        IsEditing && _editor is not null && ReferenceEquals(_editor.Parent, frozen ? _frozenWindow : _window)
            ? _editor
            : null;

    private void RaiseStatusChanges()
    {
        if (FrameworkElementAutomationPeer.FromElement(this) is DataGridAutomationPeer peer)
        {
            peer.RefreshStatuses(AutomationPeer.ListenerExists(AutomationEvents.PropertyChanged));
        }
    }

    private bool Commit(bool refocus)
    {
        var session = _editSession;
        if (!Apply())
        {
            return false;
        }
        if (session == _editSession && IsEditing)
        {
            CloseEditor(refocus);
        }
        return true;
    }

    // Hands the host the editor's text, and leaves the editor open.
    private bool Apply()
    {
        if (_editor is null || _edit is not { } edit)
        {
            return true;
        }
        if (_committing)
        {
            return false;
        }
        var text = EditorText(_editor);
        // Text the editor opened with is no change: a NULL cell stays NULL.
        if (string.Equals(text, _editText, StringComparison.Ordinal))
        {
            return true;
        }
        var session = _editSession;
        var args = new GridEditCommittingEventArgs(edit.Row, edit.Column, text);
        _committing = true;
        try
        {
            CellEditCommitting?.Invoke(this, args);
        }
        finally
        {
            _committing = false;
        }
        if (session != _editSession || !IsEditing)
        {
            return true;
        }
        if (!string.IsNullOrEmpty(args.Error))
        {
            ShowEditError(args.Error);
            return false;
        }
        _editText = text;
        return true;
    }

    private void Cancel(bool refocus)
    {
        if (IsEditing)
        {
            CloseEditor(refocus);
        }
    }

    // The editor closes either way, its ToolTip with it, so the host shows a refused commit's Error itself.
    private void CommitOrCancel(bool refocus)
    {
        if (!Commit(refocus))
        {
            Cancel(refocus);
        }
    }

    private void OpenEditor(int row, int column, string text)
    {
        ClearCellTip();
        // A TextBox animates its Height from the last size it showed and then sets it to NaN, so no edit reuses one.
        if (_editor is { Parent: Panel pane } last)
        {
            pane.Children.Remove(last);
        }
        var editor = _editor = CreateEditor();
        (column < _columns.FrozenCount ? _frozenWindow : _window).Children.Add(editor);
        _editSession++;
        _edit = (row, column);
        // Before the text: a TextBox that takes no returns keeps only the first line.
        editor.AcceptsReturn = text.AsSpan().IndexOfAny('\r', '\n') >= 0;
        _newline = text.Contains("\r\n", StringComparison.Ordinal) ? "\r\n"
            : text.Contains('\n', StringComparison.Ordinal) ? "\n"
            : "\r";
        editor.Text = text;
        // What the TextBox holds, so a value with mixed line breaks opened and left is no change.
        _editText = EditorText(editor);
        AutomationProperties.SetName(editor, _names[column]);
        PlaceEditor();
        // Focus needs the box in the tree, not loaded, so keys typed right after F2 or Tab reach it, not the grid.
        editor.ApplyTemplate();
        FocusEditor(editor);
    }

    // A grid out of the tree could not focus the box; selecting again here would select over typed text.
    private void OnEditorLoaded(object sender, RoutedEventArgs e)
    {
        if (IsEditing && sender is TextBox editor && ReferenceEquals(editor, _editor)
            && editor.FocusState == FocusState.Unfocused)
        {
            FocusEditor(editor);
        }
    }

    private static void FocusEditor(TextBox editor)
    {
        editor.Focus(FocusState.Programmatic);
        editor.SelectAll();
    }

    // In the window the rows sit in, so it scrolls with them; called wherever the focus box moves.
    private void PlaceEditor()
    {
        if (_editor is null || _edit is not { } edit || !Contains(edit.Row, edit.Column))
        {
            return;
        }
        Canvas.SetLeft(_editor, _columns.PaneX(edit.Column));
        Canvas.SetTop(_editor, RowTop(edit.Row) - _originY);
        _editor.Width = _columns.Width(edit.Column);
        _editor.TextWrapping = _heights is null ? TextWrapping.NoWrap : TextWrapping.Wrap;
        // A TextBox is as tall as a Normal row; a shorter or taller one moves its text by half the difference.
        var theme = Application.Current.Resources.TryGetValue("TextControlThemePadding", out var padding)
            && padding is Thickness thickness ? thickness : new Thickness(10, 5, 6, 6);
        var shift = (_rowHeight - _headerHeight) / 2;
        _editor.Padding = new Thickness(
            theme.Left, Math.Max(0, theme.Top + shift), theme.Right, Math.Max(0, theme.Bottom + shift));
        if (_heights is not null)
        {
            // Over a wrapped cell the box wraps too and covers the row, however many lines the row shows.
            var height = RowHeightOf(edit.Row);
            _editor.Height = double.NaN;
            _editor.MinHeight = height;
            _editor.MaxHeight = Math.Max(height, _rowHeight * EditorMaxRows);
        }
        else if (_editor.AcceptsReturn)
        {
            _editor.Height = double.NaN;
            _editor.MinHeight = _rowHeight;
            _editor.MaxHeight = _rowHeight * EditorMaxRows;
        }
        else
        {
            _editor.Height = _rowHeight;
            _editor.MinHeight = 0;
            _editor.MaxHeight = double.PositiveInfinity;
        }
    }

    private void CloseEditor(bool refocus)
    {
        _edit = null;
        if (_editor is null)
        {
            return;
        }
        ClearEditError();
        // Before the editor hides, so the focus stays in the grid rather than moving on.
        if (refocus)
        {
            Focus(FocusState.Programmatic);
        }
        _editor.Visibility = Visibility.Collapsed;
        UpdateFocusBox();
    }

    // TextBox keeps a line break as CR; the value gets back the line break style it opened with.
    private string EditorText(TextBox editor)
    {
        var text = editor.Text;
        if (!editor.AcceptsReturn)
        {
            return text;
        }
        return text.Replace("\r\n", "\r", StringComparison.Ordinal).Replace('\n', '\r')
            .Replace("\r", _newline, StringComparison.Ordinal);
    }

    private TextBox CreateEditor()
    {
        var editor = new TextBox
        {
            MinWidth = 0,
            MinHeight = 0,
            TextWrapping = TextWrapping.NoWrap,
        };
        ApplyEditorFont(editor);
        editor.Loaded += OnEditorLoaded;
        editor.PreviewKeyDown += OnEditorKeyDown;
        // Arrows and paging the TextBox leaves would reach the ScrollViewer around it and scroll the grid.
        editor.KeyDown += (_, e) => e.Handled |= e.Key is VirtualKey.Up or VirtualKey.Down or VirtualKey.Left
            or VirtualKey.Right or VirtualKey.PageUp or VirtualKey.PageDown or VirtualKey.Home or VirtualKey.End;
        editor.LostFocus += OnEditorLostFocus;
        editor.TextChanged += (sender, _) =>
        {
            if (IsEditing && ReferenceEquals(sender, _editor))
            {
                PendingEditChanged?.Invoke(this, EventArgs.Empty);
            }
        };
        // The grid has put the cell in view; for an editor in the frozen header the ScrollViewer would move too.
        editor.BringIntoViewRequested += (_, e) => e.Handled = true;
        return editor;
    }

    // TextBox scales its text with the text scale factor, as the painter's size already is.
    private void ApplyEditorFont(TextBox editor)
    {
        editor.FontFamily = new FontFamily(Painter.FamilyName);
        editor.FontSize = _cellFontSize;
    }

    private void OnEditorKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (HandleEditorKey(e.Key, IsDown(VirtualKey.Control), IsDown(VirtualKey.Shift)))
        {
            e.Handled = true;
        }
    }

    // Focus moving to the editor's own menus comes back. The event comes late, so it may be from the last edit's box.
    private void OnEditorLostFocus(object sender, RoutedEventArgs e)
    {
        if (_editor is null || !ReferenceEquals(sender, _editor) || !IsEditing || EditorFocused
            || _editor.ContextFlyout is { IsOpen: true } || _editor.SelectionFlyout is { IsOpen: true })
        {
            return;
        }
        CommitOrCancel(refocus: false);
    }

    private void ShowEditError(string error)
    {
        if (_editor is null)
        {
            return;
        }
        var tip = _editorTip ??= new ToolTip();
        tip.Content = error;
        ToolTipService.SetToolTip(_editor, tip);
        tip.IsOpen = true;
        AutomationProperties.SetFullDescription(_editor, error);
        // The focus stays in the editor, so a screen reader hears the error only from this.
        FrameworkElementAutomationPeer.FromElement(_editor)?.RaiseNotificationEvent(AutomationNotificationKind.ActionAborted,
            AutomationNotificationProcessing.ImportantMostRecent, error, "TablePro.DataGrid.EditRefused");
    }

    private void ClearEditError()
    {
        if (_editor is null)
        {
            return;
        }
        if (_editorTip is not null)
        {
            _editorTip.IsOpen = false;
        }
        ToolTipService.SetToolTip(_editor, null);
        AutomationProperties.SetFullDescription(_editor, string.Empty);
    }
}

public sealed class GridEditStartingEventArgs(int row, int column, Func<string> whole, bool inPlace) : EventArgs
{
    private string? _text;

    public int Row { get; } = row;

    public int Column { get; } = column;

    // True for Tab and BeginTextEdit, which want the TextBox; false for Enter, F2 and a double-click.
    public bool InPlace { get; } = inPlace;

    // The editor's text: the cell's whole value until the host sets it. Read when asked for, since a cell the host
    // refuses can hold megabytes.
    public string Text
    {
        get => _text ??= whole();
        set => _text = value;
    }

    public bool Cancel { get; set; }
}

public sealed class GridEditCommittingEventArgs(int row, int column, string text) : EventArgs
{
    public int Row { get; } = row;

    public int Column { get; } = column;

    public string Text { get; } = text;

    // Set to refuse the text: the editor stays open and shows it.
    public string? Error { get; set; }
}
