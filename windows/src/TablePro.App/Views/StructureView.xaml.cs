using System.Runtime.InteropServices;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.DataGrid.Model;
using TablePro.Interop;
using Windows.ApplicationModel.DataTransfer;

namespace TablePro.App.Views;

// A table's columns, indexes, foreign keys and CREATE script, read through its tab. A table the connection may change
// is edited in the designer (docs/decisions/0034-table-designer.md); a view, or a table on a read-only connection, is
// shown read only, as on macOS.
public sealed partial class StructureView : UserControl
{
    private static readonly string[] ColumnHeaders =
    [
        "StructureHeaderName",
        "StructureHeaderType",
        "StructureHeaderNullable",
        "StructureHeaderDefault",
        "StructureHeaderPrimaryKey",
        "StructureHeaderAutoIncrement",
        "StructureHeaderComment",
    ];

    private static readonly string[] IndexHeaders =
    [
        "StructureHeaderName",
        "StructureHeaderColumns",
        "StructureHeaderUnique",
        "StructureHeaderCondition",
    ];

    private static readonly string[] ForeignKeyHeaders =
    [
        "StructureHeaderName",
        "StructureHeaderColumns",
        "StructureHeaderRefTable",
        "StructureHeaderRefColumns",
        "StructureHeaderRefSchema",
        "StructureHeaderOnDelete",
        "StructureHeaderOnUpdate",
    ];

    private readonly TableTab _tab;
    private readonly Func<FrameworkElement> _owner;
    private TableStructure? _shown;
    private TableDesignerView? _designer;

    // Why the designer did not open, kept over the read-only structure until Retry opens it.
    private CoreError? _designFailure;

    // The engine edits no table structure, so the designer is not asked for again.
    private bool _readOnly;
    private Section _section;
    private int _reading;
    private string[] _headers = [];
    private List<string?[]> _rows = [];

    internal StructureView(TableTab tab, Func<FrameworkElement> owner)
    {
        InitializeComponent();
        _tab = tab;
        _owner = owner;
        StructureGrid.SizeColumnsToContent = true;
        // The rows are held here, so a header click sorts them here, as the macOS structure grid sorts.
        StructureGrid.SortRequested += (_, sort) => ShowRows(sort);
        DisplaySettings.Follow(StructureGrid);
    }

    private enum Section
    {
        Columns,
        Indexes,
        ForeignKeys,
        Options,
        Ddl,
    }

    // The designer's draft or save changed, which the tab's commands and close prompt read.
    internal event EventHandler? DesignChanged;

    internal event EventHandler? FileAccessRequested;

    // Null while the structure shows read only.
    internal TableDesignerView? Designer => _designer is { Design: not null } designer ? designer : null;

    internal DataGridView Grid => StructureGrid;

    // The script while it shows, so Copy and Select All in the Edit menu reach it.
    internal TextBox? TextTarget => DdlText.Visibility == Visibility.Visible ? DdlText : null;

    // Reads that overlap share one in the tab; only the last asked for is shown.
    internal async Task LoadAsync(bool refresh)
    {
        var reading = ++_reading;
        ErrorBar.IsOpen = false;
        RefreshButton.IsEnabled = false;
        ShowLoading(_shown is null && Designer is null);
        await OpenDesignerAsync().ConfigureAwait(true);
        await _tab.RefreshStaleDesignAsync().ConfigureAwait(true);
        var structure = await _tab.LoadStructureAsync(refresh).ConfigureAwait(true);
        if (reading != _reading)
        {
            return;
        }

        RefreshButton.IsEnabled = true;
        ShowLoading(false);
        // Null when the read failed, which ShowFailure says, or the tab closed.
        if (structure is null)
        {
            ShowSection();
            return;
        }

        // An older read that failed while this one ran said so; this one stands. Why the designer did not open stays.
        ErrorBar.IsOpen = false;
        if (_designFailure is { } failure)
        {
            ShowFailure(failure);
        }

        if (!ReferenceEquals(structure, _shown))
        {
            _shown = structure;
        }

        ShowSection();
    }

    // What was shown before stays under the bar.
    // The object menu's Show DDL opens the CREATE statement itself.
    internal void ShowDdl() => DdlItem.IsSelected = true;

    internal void ShowFailure(CoreError failure)
    {
        ShowLoading(false);
        ErrorBar.Message = Strings.Error(failure);
        FileAccessButton.Visibility = FileAccessRefusal.Is(failure) ? Visibility.Visible : Visibility.Collapsed;
        // Narrator reads an InfoBar when it opens, not when its text changes.
        ErrorBar.IsOpen = false;
        ErrorBar.IsOpen = true;
    }

    internal void FocusContent()
    {
        if (DdlText.Visibility == Visibility.Visible)
        {
            DdlText.Focus(FocusState.Programmatic);
        }
        else if (DesignerHost.Visibility == Visibility.Visible && Designer is { } designer)
        {
            designer.FocusContent();
        }
        else if (StructureGrid.Visibility == Visibility.Visible)
        {
            StructureGrid.Focus(FocusState.Programmatic);
        }
        else
        {
            Sections.Focus(FocusState.Programmatic);
        }
    }

    // Opened once per tab; one the core refuses leaves the structure read only, with the reason on the bar.
    private async Task OpenDesignerAsync()
    {
        if (Designer is not null || _readOnly || !_tab.OffersDesign)
        {
            return;
        }

        var designer = _designer ??= CreateDesigner();
        _designFailure = null;
        try
        {
            if (await _tab.OpenDesignAsync(designer).ConfigureAwait(true) is { } design)
            {
                designer.Attach(design, _tab.References);
            }
        }
        catch (TableProException exception) when (exception.Error.Code == "designer.unsupported")
        {
            // An engine that edits no structure shows it read only, with nothing to say about it.
            _readOnly = true;
        }
        catch (TableProException exception)
        {
            _designFailure = exception.Error;
            ShowFailure(exception.Error);
        }
        catch (Exception exception) when (exception is ObjectDisposedException or OperationCanceledException)
        {
            // The tab let go of its session while the designer opened; the read-only structure stays.
        }
    }

    private TableDesignerView CreateDesigner()
    {
        var designer = new TableDesignerView(_owner);
        // The tab read its rows again as the save landed; the CREATE script follows the table as it is now.
        designer.Saved += async (_, _) => await LoadAsync(refresh: true).ConfigureAwait(true);
        designer.DesignChanged += (_, _) =>
        {
            OptionsItem.Visibility = designer.Design is { Abilities.TableOptions: true }
                ? Visibility.Visible
                : Visibility.Collapsed;
            DesignChanged?.Invoke(this, EventArgs.Empty);
        };
        DesignerHost.Child = designer;
        return designer;
    }

    // Empty where the server gave no default, comment, condition or action, since the grid words a null cell NULL.
    private static (string[] Headers, List<string?[]> Rows, string Empty) ListFor(
        TableStructure structure,
        Section section) => section switch
        {
            Section.Indexes => (
                Headers(IndexHeaders),
                structure.Indexes.Select(index => Row(
                    index.Name,
                    Strings.List(index.Keys),
                    YesNo(index.Unique),
                    index.Predicate ?? string.Empty)).ToList(),
                Strings.Get("StructureNoIndexes")),
            Section.ForeignKeys => (
                Headers(ForeignKeyHeaders),
                structure.ForeignKeys.Select(key => Row(
                    key.Name,
                    Strings.List(key.Columns),
                    key.ReferencedTable,
                    Strings.List(key.ReferencedColumns),
                    key.ReferencedSchema ?? string.Empty,
                    key.OnDelete ?? string.Empty,
                    key.OnUpdate ?? string.Empty)).ToList(),
                Strings.Get("StructureNoForeignKeys")),
            _ => (
                Headers(ColumnHeaders),
                structure.Columns.Select(column => Row(
                    column.Name,
                    column.TypeName,
                    YesNo(column.Nullable),
                    column.DefaultValue ?? string.Empty,
                    YesNo(column.PrimaryKey),
                    YesNo(column.AutoIncrement),
                    column.Comment ?? string.Empty)).ToList(),
                Strings.Get("StructureNoColumns")),
        };

    private static string[] Headers(string[] names) => [.. names.Select(Strings.Get)];

    private static string?[] Row(params string?[] cells) => cells;

    private static string YesNo(bool value) => Strings.Get(value ? "StructureYes" : "StructureNo");

    private void ShowSection()
    {
        CopyButton.Visibility = Visibility.Collapsed;
        if (_section == Section.Ddl)
        {
            DesignerHost.Visibility = Visibility.Collapsed;
            // The grid lets go of its rows, so a copy from the menu cannot reach a list no longer shown.
            StructureGrid.SetData(null);
            StructureGrid.Visibility = Visibility.Collapsed;
            DdlText.Text = _shown?.Ddl ?? string.Empty;
            DdlText.Visibility = _shown?.Ddl is null ? Visibility.Collapsed : Visibility.Visible;
            CopyButton.Visibility = DdlText.Visibility;
            ShowEmpty(_shown is not null && _shown.Ddl is null ? Strings.Get("StructureNoDdl") : null);
            return;
        }

        DdlText.Visibility = Visibility.Collapsed;
        if (Designer is { } designer)
        {
            StructureGrid.SetData(null);
            StructureGrid.Visibility = Visibility.Collapsed;
            ShowEmpty(null);
            DesignerHost.Visibility = Visibility.Visible;
            designer.ShowSection(_section switch
            {
                Section.Indexes => TableDesignerView.Section.Indexes,
                Section.ForeignKeys => TableDesignerView.Section.ForeignKeys,
                Section.Options => TableDesignerView.Section.Options,
                _ => TableDesignerView.Section.Columns,
            });
            return;
        }

        DesignerHost.Visibility = Visibility.Collapsed;
        if (_shown is not { } structure)
        {
            return;
        }

        var (headers, rows, empty) = ListFor(structure, _section);
        _headers = headers;
        _rows = rows;
        if (rows.Count == 0)
        {
            StructureGrid.SetData(null);
            StructureGrid.Visibility = Visibility.Collapsed;
            ShowEmpty(empty);
            return;
        }

        ShowEmpty(null);
        StructureGrid.Visibility = Visibility.Visible;
        ShowRows(GridSort.None);
    }

    // The grid keeps its column widths across a sort, since the headers stay the same.
    private void ShowRows(GridSort sort)
    {
        IEnumerable<string?[]> rows = _rows;
        if (sort.Direction != SortDirection.None && sort.Column >= 0 && sort.Column < _headers.Length)
        {
            var column = sort.Column;
            rows = sort.Direction == SortDirection.Ascending
                ? _rows.OrderBy(row => row[column], StringComparer.CurrentCultureIgnoreCase)
                : _rows.OrderByDescending(row => row[column], StringComparer.CurrentCultureIgnoreCase);
        }

        StructureGrid.SetData(new TextGridData(_headers, [.. rows]));
        StructureGrid.Sort = sort;
    }

    private void ShowEmpty(string? text)
    {
        EmptyText.Text = text ?? string.Empty;
        EmptyText.Visibility = text is null ? Visibility.Collapsed : Visibility.Visible;
    }

    private void ShowLoading(bool loading)
    {
        LoadingRing.IsActive = loading;
        LoadingRing.Visibility = loading ? Visibility.Visible : Visibility.Collapsed;
    }

    private void OnSectionChanged(SelectorBar sender, SelectorBarSelectionChangedEventArgs args)
    {
        var item = sender.SelectedItem;
        if (item is null)
        {
            return;
        }

        Section section;
        if (ReferenceEquals(item, IndexesItem))
        {
            section = Section.Indexes;
        }
        else if (ReferenceEquals(item, ForeignKeysItem))
        {
            section = Section.ForeignKeys;
        }
        else if (ReferenceEquals(item, OptionsItem))
        {
            section = Section.Options;
        }
        else if (ReferenceEquals(item, DdlItem))
        {
            section = Section.Ddl;
        }
        else
        {
            section = Section.Columns;
        }

        if (section != _section)
        {
            _section = section;
            ShowSection();
        }
    }

    private void OnCopyDdl(object sender, RoutedEventArgs e)
    {
        if (_shown?.Ddl is not { } ddl)
        {
            return;
        }

        var package = new DataPackage();
        package.SetText(ddl);
        try
        {
            Clipboard.SetContent(package);
            Clipboard.Flush();
        }
        catch (COMException)
        {
            // Another program holds the clipboard open; pressing the button again copies once it lets go.
        }
    }

    // A draft is dropped only once the user agrees, and the table is then read again as the server defines it now.
    private async void OnRefresh(object sender, RoutedEventArgs e)
    {
        if (Designer?.Design is { } design)
        {
            if (design.HasChanges && !await RowEditDialogs.ConfirmReloadAsync(_owner(), Strings.Get("DesignRefreshDiscards"))
                    .ConfigureAwait(true))
            {
                return;
            }

            await design.ReloadAsync().ConfigureAwait(true);
        }

        await LoadAsync(refresh: true).ConfigureAwait(true);
    }

    private async void OnRetry(object sender, RoutedEventArgs e) =>
        await LoadAsync(refresh: true).ConfigureAwait(true);

    private void OnAllowFileAccess(object sender, RoutedEventArgs e) =>
        FileAccessRequested?.Invoke(this, EventArgs.Empty);
}
