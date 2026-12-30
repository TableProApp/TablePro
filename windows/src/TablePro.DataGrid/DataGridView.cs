using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Hosting;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Shapes;
using TablePro.DataGrid.Automation;
using TablePro.DataGrid.Model;
using TablePro.Graphics;
using Windows.Foundation;
using TerraFX.Interop.DirectX;
using TerraFX.Interop.Windows;
using Windows.UI.ViewManagement;
using static TerraFX.Interop.DirectX.DirectX;
using static TerraFX.Interop.DirectX.DWRITE_FACTORY_TYPE;

namespace TablePro.DataGrid;

// The design and its gate: windows/docs/decisions/0003-data-grid-control.md.
[System.Diagnostics.CodeAnalysis.SuppressMessage("Design", "CA1001",
    Justification = "The cache goes with the data: SetData replaces or drops it, and its cursor's handle frees itself.")]
public sealed partial class DataGridView : UserControl, IGridWindow
{
    private const double OriginStep = 4096;
    private const double BaseRowHeight = 32;
    private const int ContentSampleRows = 30;
    private const int ContentSampleRowsWide = 10;
    private const int ContentSampleWideColumns = 50;
    private const int ContentSampleCharacters = 50;
    private const double ContentMinimumWidth = 60;
    private const double ContentMaximumWidth = 800;
    private const float BaseFontSize = 14;
    private const double MinimumFontSize = 8;
    private const double MaximumFontSize = 36;

    [ThreadStatic]
    private static SurfaceDevice? s_device;

    private readonly ScrollViewer _scroller;
    private readonly PaneContent _content;
    private readonly RowWindow _window;
    private readonly ItemsRepeater _rows;
    private readonly PaneContent _frozenContent;
    private readonly RowWindow _frozenWindow;
    private readonly ItemsRepeater _frozenRows;
    private readonly ItemsRepeater _header;
    private readonly Canvas _corner;
    private readonly Rectangle _selectionBox;
    private readonly Rectangle _frozenSelectionBox;
    private readonly Border _focusBox;
    private readonly Border _frozenFocusBox;
    private readonly RowsLayout _rowsLayout;
    private readonly RowsLayout _frozenRowsLayout;
    private readonly HeaderLayout _headerLayout;
    private readonly ElementPool _rowPool;
    private readonly ElementPool _frozenRowPool;
    private readonly ElementPool _headerPool;
    private readonly List<HeaderCell> _cornerCells = [];
    private readonly GridSelection _selection = new();
    private readonly UISettings _settings = new();

    private IGridData? _data;
    private EditedGridData? _edited;
    private CellCache? _cache;
    private IndexList _items = new(0);
    private IndexList _columnItems = new(0);
    private string[] _names = [];
    private string?[] _maskNotes = [];
    private bool[] _sizedByUser = [];
    private bool _sizedToRows;
    private GridColumns _columns = new(0, 140);
    private GridSort _sort = GridSort.None;
    private CellPainter? _painter;
    private float _scale = 1;
    private double _textScale = 1;
    private double _rowHeight = BaseRowHeight;
    private double _headerHeight = BaseRowHeight;
    private GridRowHeight _rowHeightChoice = GridRowHeight.Normal;
    private Interop.GridDateFormat _dateFormat;
    private bool _alternatesRows;
    private string? _cellFontFamily;
    private double _cellFontSize = BaseFontSize;
    private string _nullText = CellPainter.NullWord;
    private double _viewX;
    private double _viewY;
    private double _originY;
    private double _insetLeft;
    private double _insetTop;
    private (int First, int Last) _rowWindow = (0, -1);
    private (int First, int Last) _columnWindow = (0, -1);
    private int _layoutVersion;
    private int _selectionVersion;
    private int _rowNumberDigits;
    private bool _redrawQueued;
    private bool _hooked;
    private XamlRoot? _hookedRoot;

    public DataGridView()
    {
        Brushes = new GridBrushes();
        _rowsLayout = new RowsLayout(this, frozen: false, Counters.Layout);
        _frozenRowsLayout = new RowsLayout(this, frozen: true, Counters.FrozenLayout);
        _headerLayout = new HeaderLayout(this);
        _rowPool = new ElementPool(() => new DrawnRow(this, frozen: false));
        _frozenRowPool = new ElementPool(() => new DrawnRow(this, frozen: true));
        _headerPool = new ElementPool(() => new HeaderCell(this));

        _rows = new ItemsRepeater { Layout = _rowsLayout, ItemTemplate = _rowPool, ItemsSource = _items };
        _frozenRows = new ItemsRepeater { Layout = _frozenRowsLayout, ItemTemplate = _frozenRowPool, ItemsSource = _items };
        _header = new ItemsRepeater
        {
            Layout = _headerLayout,
            ItemTemplate = _headerPool,
            ItemsSource = _columnItems,
            HorizontalAlignment = HorizontalAlignment.Left,
        };
        _selectionBox = new Rectangle { IsHitTestVisible = false, Visibility = Visibility.Collapsed, Fill = Brushes.Selection };
        _frozenSelectionBox = new Rectangle { IsHitTestVisible = false, Visibility = Visibility.Collapsed, Fill = Brushes.Selection };
        _focusBox = new Border
        {
            IsHitTestVisible = false,
            Visibility = Visibility.Collapsed,
            BorderThickness = new Thickness(2),
            BorderBrush = Brushes.Focus,
        };
        _frozenFocusBox = new Border
        {
            IsHitTestVisible = false,
            Visibility = Visibility.Collapsed,
            BorderThickness = new Thickness(2),
            BorderBrush = Brushes.Focus,
        };

        // Selection under the rows, focus over them, all in a window moved by the 4,096 px origin.
        _window = new RowWindow();
        _window.Children.Add(_selectionBox);
        _window.Children.Add(_rows);
        _window.Children.Add(_focusBox);
        // ScrollViewer's headers require left-aligned content.
        _content = new PaneContent(this, frozen: false)
        {
            Background = Brushes.Clear,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
        };
        _content.Children.Add(_window);

        _frozenWindow = new RowWindow();
        _frozenWindow.Children.Add(_frozenSelectionBox);
        _frozenWindow.Children.Add(_frozenRows);
        _frozenWindow.Children.Add(_frozenFocusBox);
        // Opaque: ScrollViewer lays its left header over the content, which scrolls on beneath it.
        _frozenContent = new PaneContent(this, frozen: true)
        {
            Background = Brushes.Background,
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
        };
        _frozenContent.Children.Add(_frozenWindow);

        _corner = new Canvas { HorizontalAlignment = HorizontalAlignment.Left, VerticalAlignment = VerticalAlignment.Top };

        _scroller = new ScrollViewer
        {
            Content = _content,
            TopHeader = new HeaderRow
            {
                HorizontalAlignment = HorizontalAlignment.Left,
                Children = { _header, _moveLayer },
            },
            LeftHeader = _frozenContent,
            TopLeftHeader = _corner,
            HorizontalScrollMode = ScrollMode.Enabled,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Visible,
            VerticalScrollMode = ScrollMode.Enabled,
            VerticalScrollBarVisibility = ScrollBarVisibility.Visible,
            ZoomMode = ZoomMode.Disabled,
            IsTabStop = false,
            Background = Brushes.Background,
            // NaN turns anchoring off: recycled rows as anchors moved the offset, so the grid holds its own first row.
            HorizontalAnchorRatio = double.NaN,
            VerticalAnchorRatio = double.NaN,
        };
        _scroller.ViewChanging += (_, e) => FollowScroller(e.NextView.HorizontalOffset, e.NextView.VerticalOffset);
        _scroller.ViewChanged += (_, _) => FollowScroller(_scroller.HorizontalOffset, _scroller.VerticalOffset);
        _scroller.SizeChanged += (_, _) => MeasureInsets();
        _header.SizeChanged += (_, _) => MeasureInsets();
        _frozenContent.SizeChanged += (_, _) => MeasureInsets();
        Content = _scroller;
        InitializeCellTips();
        InitializeColumnMoves();

        IsTabStop = true;
        UseSystemFocusVisuals = false;
        AutomationProperties.SetName(this, HostStrings.Get("GridName"));
        GotFocus += (_, _) => UpdateFocusBox();
        LostFocus += (_, _) => UpdateFocusBox();
        LostFocus += (_, _) => OnRefusalFocusLost();
        Loaded += OnLoaded;
        Unloaded += OnUnloaded;
        ActualThemeChanged += (_, _) => RefreshTheme();
        InitializeInput();
        InitializeWheel();
    }

    // For the app's startup, so the first non-Latin cell finds its fallback fonts loaded even in the first grid.
    public static unsafe void WarmUpFonts()
    {
        IDWriteFactory* factory;
        if (DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED, NativeCom.Iid<IDWriteFactory>(), (IUnknown**)&factory).FAILED)
        {
            return;
        }
        FontWarmupTask = FontWarmup.Start(factory, CellPainter.PickFamily(factory), BaseFontSize, PreferSoftwareRendering);
        factory->Release();
    }

    // Draws with WARP even when a GPU is there. Read when the first grid of a thread is made.
    public static bool PreferSoftwareRendering { get; set; }

    public IGridData? Data => _data;

    public int RowCount { get; private set; }

    public int ColumnCount => _columns.Count;

    public double DefaultColumnWidth { get; set; } = 140;

    // Off, every column starts at DefaultColumnWidth; on, at the width of its header and its first rows.
    public bool SizeColumnsToContent { get; set; }

    // The widest a column sized to its content starts; a value past it ends in an ellipsis.
    public double MaximumContentColumnWidth { get; set; } = ContentMaximumWidth;

    // On, a pointer resting on a cell shows the cell's text in a tooltip, for values the column cuts.
    public bool ShowsCellTips { get; set; }

    // A column header's UIA ItemStatus, which the HeaderItem control type gives its sort order in.
    public string SortedAscendingStatus { get; set; } = HostStrings.Get("GridSortedAscending");

    public string SortedDescendingStatus { get; set; } = HostStrings.Get("GridSortedDescending");

    // What a NULL cell shows and UIA reads; null or empty is the word NULL. A copy still writes an empty cell.
    [System.Diagnostics.CodeAnalysis.AllowNull]
    public string NullText
    {
        get => _nullText;
        set
        {
            var text = string.IsNullOrEmpty(value) ? CellPainter.NullWord : value;
            if (string.Equals(_nullText, text, StringComparison.Ordinal))
            {
                return;
            }
            _nullText = text;
            if (_painter is not null)
            {
                _painter.NullText = text;
                // A column sized to its content may hold a NULL.
                if (SizeToContent())
                {
                    ColumnsChanged();
                }
                else
                {
                    InvalidateRows();
                }
            }
        }
    }

    // Null, or a family that is not installed, keeps the grid's own: Segoe UI Variable Text, or Segoe UI.
    public string? CellFontFamily
    {
        get => _cellFontFamily;
        set
        {
            if (string.Equals(_cellFontFamily, value, StringComparison.Ordinal))
            {
                return;
            }
            _cellFontFamily = value;
            if (_painter is not null)
            {
                ApplyFont();
            }
        }
    }

    // At 100% text scale; the text scale factor grows it as it grows XAML text.
    public double CellFontSize
    {
        get => _cellFontSize;
        set
        {
            var size = double.IsFinite(value) ? Math.Clamp(value, MinimumFontSize, MaximumFontSize) : BaseFontSize;
            if (size == _cellFontSize)
            {
                return;
            }
            _cellFontSize = size;
            if (_painter is not null)
            {
                ApplyFont();
            }
        }
    }

    // Grows with the cell font as the pitch always did; the header keeps the Normal height.
    public GridRowHeight RowHeightChoice
    {
        get => _rowHeightChoice;
        set
        {
            if (_rowHeightChoice == value)
            {
                return;
            }
            _rowHeightChoice = value;
            if (_painter is not null)
            {
                ApplyFont();
            }
        }
    }

    // How a date, a timestamp or a clock reads, laid out by the core; an edit and a copy keep the value's ISO text.
    public Interop.GridDateFormat DateFormat
    {
        get => _dateFormat;
        set
        {
            if (_dateFormat == value)
            {
                return;
            }
            _dateFormat = value;
            if (_cache is not null)
            {
                _cache.DateFormat = value;
            }
            if (_painter is not null)
            {
                // A column sized to its content, and a wrapped row's height, follow the text it shows now.
                var anchor = FirstRowAnchor();
                SizeToContent();
                ColumnsChanged(anchor);
            }
            DateFormatChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    // Every other row takes a light wash, as macOS's alternating rows do; high contrast draws none.
    public bool AlternatesRows
    {
        get => _alternatesRows;
        set
        {
            if (_alternatesRows == value)
            {
                return;
            }
            _alternatesRows = value;
            _layoutVersion++;
            InvalidateRows();
        }
    }

    public int FrozenColumnCount
    {
        get => _columns.FrozenCount;
        set
        {
            // The editor sits in its column's pane, which this may change.
            CommitOrCancel(EditorFocused);
            _columns.FrozenCount = value;
            ColumnsChanged();
        }
    }

    public GridSort Sort
    {
        get => _sort;
        set
        {
            var previous = _sort;
            _sort = value;
            RebindHeaders();
            RaiseSortStatus(previous, value);
        }
    }

    public CellRange SelectionRange => _selection.Range(RowCount, ColumnCount);

    public SelectionKind SelectionKind => _selection.Kind;

    public int FocusedRow => _selection.FocusRow;

    public int FocusedColumn => _selection.FocusColumn;

    public double RowHeight => _rowHeight;

    public double HeaderHeight => _headerHeight;

    public bool IsTrackingInteraction => _dragging || IsMovingColumn || _resizingColumns > 0 || IsGliding;

    public static bool IsSoftwareRendering => s_device?.IsSoftware ?? false;

    public event EventHandler<GridSort>? SortRequested;

    public event EventHandler? FocusedCellChanged;

    // The dates read another way, so a search of the shown text runs again.
    public event EventHandler? DateFormatChanged;

    // The selected cells changed without the focus moving, as Select All does, or a whole-row selection grew with them.
    public event EventHandler? SelectedCellsChanged;

    // The user dragged or fitted a column's width, which can make frozen columns too wide for the grid.
    public event EventHandler<int>? ColumnResized;

    internal GridColumns Columns => _columns;

    internal string SortStatus(SortDirection direction) => direction switch
    {
        SortDirection.Ascending => SortedAscendingStatus,
        SortDirection.Descending => SortedDescendingStatus,
        _ => string.Empty,
    };

    internal GridBrushes Brushes { get; }

    internal GridCounters Counters { get; } = new();

    internal CellPainter Painter => _painter ??= CreatePainter();

    internal float RenderScale => _scale;

    internal ScrollViewer Scroller => _scroller;

    internal ItemsRepeater RowsRepeater => _rows;

    internal ItemsRepeater FrozenRowsRepeater => _frozenRows;

    internal ItemsRepeater HeaderRepeater => _header;

    internal UIElement ScrollingPane => _content;

    internal UIElement FrozenPane => _frozenContent;

    internal Dictionary<int, UIElement> RealizedRows => _rowsLayout.Realized;

    internal Dictionary<int, UIElement> RealizedFrozenRows => _frozenRowsLayout.Realized;

    internal Dictionary<int, UIElement> RealizedHeaders => _headerLayout.Realized;

    // The background layout of every script for this grid's font, which the first non-Latin cell would pay for.
    internal static Task FontWarmupTask { get; private set; } = Task.CompletedTask;

    internal static double FontWarmupMilliseconds => FontWarmup.LastMilliseconds;

    internal int DuplicateRecycles => _rowPool.DuplicateRecycles + _frozenRowPool.DuplicateRecycles + _headerPool.DuplicateRecycles;

    internal int RowElementsCreated => _rowPool.Created + _frozenRowPool.Created;

    internal (double Left, double Top) Insets => (_insetLeft, _insetTop);

    internal double OriginYValue => _originY;

    public (int First, int Last) RowWindow => _rowWindow;

    public (int First, int Last) ColumnWindow => _columnWindow;

    public double OriginY => _originY;

    // Fonts, colors, widths, the device or the data changed: every drawn row lays out again.
    internal int LayoutVersion => unchecked((_layoutVersion * 397) ^ Painter.Version);

    // Selected cells look different only in high contrast and on a wash; row numbers always mark selected rows.
    internal int InkVersion(bool drawsSelection) => drawsSelection || Painter.Colors.HighContrast ? _selectionVersion : 0;

    // The selection box is drawn for more than the focused cell alone.
    internal bool SelectionBoxShown
    {
        get
        {
            var range = SelectionRange;
            return !range.IsEmpty && !(range.RowCount == 1 && range.ColumnCount == 1 && _selection.Kind == SelectionKind.Cells);
        }
    }

    public double PaneWidth(bool frozen) => frozen ? _columns.FrozenWidth : _columns.ScrollWidth;

    public double ColumnX(int column) => _columns.PaneX(column);

    public double ColumnWidth(int column) => _columns.Width(column);

    // ItemsRepeater makes each prepared element a ScrollViewer anchor candidate, past the rows' anchorless window.
    void IGridWindow.PrepareRow(UIElement row, int index)
    {
        row.CanBeScrollAnchor = false;
        ((DrawnRow)row).SetRow(index);
    }

    void IGridWindow.PrepareHeader(UIElement header, int column)
    {
        header.CanBeScrollAnchor = false;
        ((HeaderCell)header).Bind(column, _names[column], column == _sort.Column ? _sort.Direction : SortDirection.None);
    }

    // A cache made again after an edit or a column move reads as the grid shows, or wrapped cells lost their lines.
    private CellCache NewCache(IGridData data) =>
        new(data.OpenReader()) { KeepsLineBreaks = _wrapsText, DateFormat = _dateFormat };

    // Shows data, or nothing for null. The grid opens its own reader on this thread and disposes it with the data.
    public void SetData(IGridData? data)
    {
        CancelColumnMove();
        ClearCellTip();
        CloseRefusal();
        StopGlide();
        Cancel(EditorFocused);
        // A copy still reading the old data would read it after the host lets it go, then put it on the clipboard.
        _copy?.Cancel();
        _cache?.Dispose();
        _cache = null;
        _data = data;
        _edited = data as EditedGridData;
        if (data is not null)
        {
            _cache = NewCache(data);
        }
        RowCount = data?.RowCount ?? 0;
        _held = null;
        _unsynced = false;
        if (_wrapsText)
        {
            _heights = NewHeights(RowCount);
            // The new data shows from its top, so no row of the old data is held in place.
            _viewY = 0;
        }
        var columnCount = data?.ColumnCount ?? 0;
        var names = new string[columnCount];
        for (var column = 0; column < columnCount; column++)
        {
            names[column] = data!.GetColumnName(column);
        }
        // A sort or a refresh of one result keeps the widths, as on macOS.
        if (!names.AsSpan().SequenceEqual(_names))
        {
            _names = names;
            var frozen = _columns.FrozenCount;
            _columns = new GridColumns(columnCount, DefaultColumnWidth) { FrozenCount = frozen };
            _sizedByUser = new bool[columnCount];
            _sizedToRows = false;
        }
        if (!_sizedToRows)
        {
            SizeToContent();
        }
        _selection.Select(0, 0, extend: false);
        _sort = GridSort.None;
        _rowsLayout.Forget();
        _frozenRowsLayout.Forget();
        _headerLayout.Forget();
        _items = new IndexList(RowCount);
        _columnItems = new IndexList(columnCount);
        _rows.ItemsSource = _items;
        _frozenRows.ItemsSource = _items;
        _header.ItemsSource = _columnItems;
        _rowNumberDigits = 0;
        UpdateRowNumberWidth();
        ColumnsChanged();
        _scroller.ChangeView(0, 0, null, true);
        Follow(0, 0);
        RaiseStatusChanges();
    }

    // For a list read on a timer: the view, sort and selection stay, the selection on row where the host names one.
    public void ReplaceData(IGridData data, int? row) =>
        ReplaceData(data, row, row, hasSelectionOverride: row is not null, resetSelection: false);

    // For a table auto-refresh: keeps scroll position, column widths, sort, and PK-matched selection rows.
    public void ReplaceData(IGridData data, int? anchorRow, int? focusRow, bool resetSelection) =>
        ReplaceData(data, anchorRow, focusRow, hasSelectionOverride: anchorRow is not null && focusRow is not null, resetSelection);

    private void ReplaceData(
        IGridData data,
        int? anchorRowOverride,
        int? focusRowOverride,
        bool hasSelectionOverride,
        bool resetSelection)
    {
        ArgumentNullException.ThrowIfNull(data);
        var (x, y, sort, kind) = (_viewX, _viewY, _sort, _selection.Kind);
        var wraps = _wrapsText;
        var wrapAnchor = wraps ? FirstRowAnchor() : default;
        var savedAnchorRow = anchorRowOverride ?? _selection.AnchorRow;
        var savedAnchorColumn = _selection.AnchorColumn;
        var savedFocusRow = focusRowOverride ?? _selection.FocusRow;
        var savedFocusColumn = _selection.FocusColumn;
        SetData(data);
        // Not through Sort, which says the order out loud on every read.
        _sort = sort;
        RebindHeaders();
        if (resetSelection)
        {
            _selection.Select(0, 0, extend: false);
        }
        // Everything, kept as such, would take in the rows that are new beside the one named.
        else if (kind == SelectionKind.Rows || (kind == SelectionKind.All && hasSelectionOverride))
        {
            _selection.SelectRows(savedAnchorRow, extend: false, savedAnchorColumn);
            _selection.SelectRows(savedFocusRow, extend: true, savedFocusColumn);
        }
        else
        {
            _selection.Select(savedAnchorRow, savedAnchorColumn, extend: false);
            _selection.Select(savedFocusRow, savedFocusColumn, extend: true);
            if (kind == SelectionKind.All)
            {
                _selection.SelectAll();
            }
        }
        _selection.Clamp(RowCount, ColumnCount);
        if (wraps && RowCount > 0)
        {
            var targetRow = Math.Clamp(wrapAnchor.Row, 0, RowCount - 1);
            // Measure through targetRow so RowTop reflects wrapped rows above the viewport.
            if (targetRow > 0 || wrapAnchor.Part > 0)
            {
                for (var r = 0; r <= targetRow; r++)
                {
                    MeasureRow(r);
                }
            }
            UpdateExtent();
            // ScrollTo clamps to the ScrollViewer's extent, which takes the new height in a layout pass.
            _scroller.UpdateLayout();
            var targetY = targetRow == 0 && wrapAnchor.Part == 0
                ? 0
                : RowTop(targetRow) + (wrapAnchor.Part * RowHeightOf(targetRow));
            ScrollTo(x, targetY);
        }
        else
        {
            // ScrollTo clamps to the ScrollViewer's extent, which takes the new height in a layout pass.
            _scroller.UpdateLayout();
            ScrollTo(x, y);
        }
        UpdateSelectionBoxes();
        UpdateFocusBox();
    }

    // The data's RowCount grew, as rows of a running query arrived.
    public void RowsChanged()
    {
        if (_data is null)
        {
            return;
        }
        var count = _data.RowCount;
        if (count == RowCount)
        {
            return;
        }
        RowCount = count;
        _heights?.Grow(count);
        var moved = false;
        // New rows follow the data's last row, so they move down as the data grows.
        if (_edited is { Edits.AddedRows: > 0 })
        {
            _cache?.Clear();
            _layoutVersion++;
            moved = RemeasureRows();
            InvalidateRows();
        }
        else
        {
            _cache?.RowsChanged();
        }
        _items.Grow(count);
        var widened = UpdateRowNumberWidth();
        UpdateExtent();
        if (!_sizedToRows && SizeToContent())
        {
            ColumnsChanged();
        }
        else if (widened)
        {
            // Not ColumnsChanged: no column's own width changed, so a wrapped row keeps the height it was measured at.
            SizeFrozenPane();
            UpdateSelectionBoxes();
            UpdateFocusBox();
            InvalidateRows();
        }
        Follow(_viewX, _viewY);
        if (moved)
        {
            SyncScroller();
        }
        if (_selection.Kind != SelectionKind.Cells)
        {
            SelectedCellsChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    internal double FetchMilliseconds => _cache?.FetchMilliseconds ?? 0;

    internal long BlocksFetched => _cache?.BlocksFetched ?? 0;

    // A peer outlives the data it was made for, so a cell past the current rows or columns reads as empty.
    internal CellText Cell(int row, int column) =>
        _cache is null || !Contains(row, column)
            ? new CellText([], CellState.Missing)
            : _cache.Get(row, column, CapFor(column));

    internal bool Contains(int row, int column) => row >= 0 && row < RowCount && column >= 0 && column < ColumnCount;

    internal string CellName(int row, int column)
    {
        var cell = Cell(row, column);
        return cell.IsNull ? _nullText : cell.IsDefault ? DefaultText : ShownText(cell);
    }

    // A value the driver could not read holds its type's name, which the grid words.
    internal string ShownText(CellText cell) =>
        (cell.State & CellState.Unreadable) != 0 ? Painter.Unreadable(cell.Text) : cell.Text.ToString();

    internal void OnDeviceLost()
    {
        _layoutVersion++;
        QueueRedraw();
    }

    internal void SimulateDeviceLoss()
    {
        if (s_device is not null)
        {
            s_device.FailNextDraw = true;
        }
        _layoutVersion++;
        InvalidateRows();
    }

    internal static int DevicesLost => s_device?.DevicesLost ?? 0;

    // The text scale factor, as Windows' Make text bigger sets it; also how the tests try other sizes.
    internal void ApplyTextScale(double scale)
    {
        scale = Math.Clamp(scale, 1, 3);
        if (Math.Abs(scale - _textScale) < 0.001 && _painter is not null)
        {
            return;
        }
        _textScale = scale;
        ApplyFont();
    }

    // The text scale, family, size or row height changed: whatever the pitch sizes follows.
    private void ApplyFont()
    {
        // Taken at the old row height: the offset that shows this row is another one at the new height.
        var anchor = FirstRowAnchor();
        MeasurePitch();
        _painter?.Configure(_cellFontFamily, CellFontPixels, _painter.Colors);
        if (_editor is not null)
        {
            ApplyEditorFont(_editor);
        }
        _rowNumberDigits = 0;
        UpdateRowNumberWidth();
        SizeToContent();
        ColumnsChanged(anchor);
    }

    // 32 px rows for the 14 px font at 100% at Normal, growing with both, as a TextBlock cell's would.
    private void MeasurePitch()
    {
        var grow = _textScale * _cellFontSize / BaseFontSize;
        _rowHeight = Math.Ceiling(GridRowHeights.AtBaseFont(_rowHeightChoice) * grow);
        _headerHeight = Math.Ceiling(BaseRowHeight * grow);
    }

    private float CellFontPixels => (float)(_cellFontSize * _textScale);

    internal void ApplyRasterizationScale(double scale)
    {
        if (Math.Abs(scale - _scale) < 0.0001 || scale <= 0)
        {
            return;
        }
        _scale = (float)scale;
        _layoutVersion++;
        InvalidateRows();
    }

    internal IEnumerable<HeaderCell> HeaderCells()
    {
        foreach (var cell in _cornerCells)
        {
            yield return cell;
        }
        foreach (var (_, element) in _headerLayout.Realized)
        {
            yield return (HeaderCell)element;
        }
    }

    internal HeaderCell? HeaderCell(int column)
    {
        if (column < _columns.FrozenCount)
        {
            return column + 1 < _cornerCells.Count ? _cornerCells[column + 1] : null;
        }
        return _headerLayout.Realized.TryGetValue(column, out var element) ? (HeaderCell)element : null;
    }

    protected override AutomationPeer OnCreateAutomationPeer() => new DataGridAutomationPeer(this);

    private unsafe CellPainter CreatePainter()
    {
        s_device ??= new SurfaceDevice(ElementCompositionPreview.GetElementVisual(this).Compositor, PreferSoftwareRendering);
        _textScale = _settings.TextScaleFactor;
        MeasurePitch();
        var painter = new CellPainter(s_device, _cellFontFamily, CellFontPixels, GridColors.Resolve(ActualTheme))
        {
            DefaultText = _defaultText,
            NullText = _nullText,
            UnreadableFormat = HostStrings.Get("GridUnreadable"),
        };
        FontWarmupTask = Task.WhenAll(
            FontWarmup.Start(s_device.DWrite, painter.FamilyName, BaseFontSize, PreferSoftwareRendering),
            painter.WarmAsync((float)(DefaultColumnWidth - (CellPainter.Padding * 2)), (float)_rowHeight));
        Brushes.Apply(painter.Colors);
        foreach (var header in HeaderCells())
        {
            header.ApplyBrushes();
        }
        return painter;
    }

    // Characters the core keeps per cell: enough to fill the column with the narrowest glyphs, a quarter em each.
    internal int CapFor(int column) => _wrapsText
        ? Math.Max(256, LineCapFor(column) * MaximumWrapLines)
        : Math.Max(256, (int)Math.Ceiling(_columns.Width(column) / (0.25 * Painter.FontSize)) + 4);

    private int LineCapFor(int column) => (int)Math.Ceiling(_columns.Width(column) / (0.25 * Painter.FontSize)) + 4;

    private void OnLoaded(object sender, RoutedEventArgs e)
    {
        _ = Painter;
        if (_wrapsText && _heights is null)
        {
            // Wrap was asked before the grid had a painter to measure lines with.
            _heights = NewHeights(RowCount);
            ColumnsChanged();
        }
        MeasureInsets();
        // A tab moved to another window can load there before its old window unloads it, still bound to the old one.
        Unhook();
        Hook();
        ApplyTextScale(_settings.TextScaleFactor);
        RefreshTheme();
    }

    private void OnUnloaded(object sender, RoutedEventArgs e)
    {
        // That late Unloaded would throw away the rows just drawn, and nothing would draw them again.
        if (IsLoaded)
        {
            return;
        }
        CancelColumnMove();
        StopGlide();
        ClearCellTip();
        CloseRefusal();
        // As when the editor loses focus, so text typed into a grid that leaves the window still reaches the host.
        CommitOrCancel(refocus: false);
        foreach (var rows in new[]
        {
            _rowsLayout.Realized.Values, _frozenRowsLayout.Realized.Values,
            _rowsLayout.Replaced, _frozenRowsLayout.Replaced, _rowPool.Pooled, _frozenRowPool.Pooled,
        })
        {
            foreach (var row in rows)
            {
                ((DrawnRow)row).Release();
            }
        }
        Unhook();
    }

    private void Hook()
    {
        _hooked = true;
        _settings.TextScaleFactorChanged += OnTextScaleChanged;
        _settings.ColorValuesChanged += OnColorsChanged;
        _hookedRoot = XamlRoot;
        if (_hookedRoot is not null)
        {
            _hookedRoot.Changed += OnXamlRootChanged;
            ApplyRasterizationScale(_hookedRoot.RasterizationScale);
        }
    }

    private void Unhook()
    {
        if (!_hooked)
        {
            return;
        }
        _hooked = false;
        _settings.TextScaleFactorChanged -= OnTextScaleChanged;
        _settings.ColorValuesChanged -= OnColorsChanged;
        if (_hookedRoot is not null)
        {
            _hookedRoot.Changed -= OnXamlRootChanged;
            _hookedRoot = null;
        }
    }

    // UISettings calls back on its own thread; HighContrastChanged needs a CoreWindow (0x80070490).
    private void OnTextScaleChanged(UISettings sender, object args) =>
        DispatcherQueue.TryEnqueueUi(() => ApplyTextScale(_settings.TextScaleFactor));

    private void OnColorsChanged(UISettings sender, object args) => DispatcherQueue.TryEnqueueUi(RefreshTheme);

    private void OnXamlRootChanged(XamlRoot sender, XamlRootChangedEventArgs args) =>
        ApplyRasterizationScale(sender.RasterizationScale);

    internal void RefreshTheme()
    {
        var colors = GridColors.Resolve(ActualTheme);
        Painter.Configure(Painter.FontSize, colors);
        Brushes.Apply(colors);
        foreach (var header in HeaderCells())
        {
            header.ApplyBrushes();
        }
        _layoutVersion++;
        InvalidateRows();
    }

    // With an anchor, the row heights changed and that row stays first in view.
    private void ColumnsChanged((int Row, double Part)? held = null)
    {
        // A wider column may show the value whole now.
        ClearCellTip();
        CloseRefusal();
        _layoutVersion++;
        _content.Width = _columns.ScrollWidth;
        _header.Height = HeaderHeight;
        SizeFrozenPane();
        // A wrapped row's height follows its columns' widths.
        var moved = RemeasureRows(held);
        UpdateExtent();
        _columnWindow = (0, -1);
        Follow(_viewX, _viewY);
        UpdateSelectionBoxes();
        UpdateFocusBox();
        InvalidateRows();
        if (moved)
        {
            SyncScroller();
        }
    }

    private void SizeFrozenPane()
    {
        _frozenContent.Width = _columns.FrozenWidth;
        _corner.Width = _columns.FrozenWidth;
        _corner.Height = HeaderHeight;
        RebuildCorner();
    }

    private void UpdateExtent()
    {
        _content.Height = TotalHeight;
        _frozenContent.Height = TotalHeight;
    }

    private void RebuildCorner()
    {
        var needed = _columns.FrozenCount + 1;
        while (_cornerCells.Count < needed)
        {
            var cell = new HeaderCell(this);
            _cornerCells.Add(cell);
            _corner.Children.Add(cell);
        }
        while (_cornerCells.Count > needed)
        {
            var last = _cornerCells[^1];
            _cornerCells.RemoveAt(_cornerCells.Count - 1);
            _corner.Children.Remove(last);
        }
        _cornerCells[0].Bind(-1, "", SortDirection.None);
        _cornerCells[0].Width = _columns.RowHeaderWidth;
        _cornerCells[0].Height = HeaderHeight;
        for (var column = 0; column < _columns.FrozenCount; column++)
        {
            var cell = _cornerCells[column + 1];
            cell.Bind(column, _names[column], column == _sort.Column ? _sort.Direction : SortDirection.None);
            cell.Width = _columns.Width(column);
            cell.Height = HeaderHeight;
            Canvas.SetLeft(cell, _columns.PaneX(column));
        }
    }

    // A column with a note, such as "Masked: Email", shows the masked mark, the note its tooltip and UIA help text.
    public void SetMaskedColumns(IReadOnlyList<string?> notes)
    {
        ArgumentNullException.ThrowIfNull(notes);
        _maskNotes = [.. notes];
        RebindHeaders();
    }

    internal string? MaskNote(int column) => column >= 0 && column < _maskNotes.Length ? _maskNotes[column] : null;

    private void RebindHeaders()
    {
        RebuildCorner();
        foreach (var (column, element) in _headerLayout.Realized)
        {
            ((HeaderCell)element).Bind(column, _names[column], column == _sort.Column ? _sort.Direction : SortDirection.None);
        }
    }

    // True when the row numbers take another width.
    private bool UpdateRowNumberWidth()
    {
        var digits = Math.Max(3, RowCount.ToString(System.Globalization.CultureInfo.InvariantCulture).Length);
        if (digits == _rowNumberDigits && _painter is not null)
        {
            return false;
        }
        _rowNumberDigits = digits;
        Span<char> zeros = stackalloc char[digits];
        zeros.Fill('0');
        var before = _columns.RowHeaderWidth;
        _columns.RowHeaderWidth = Math.Ceiling(Painter.Measure(zeros)) + (CellPainter.RowNumberPadding * 2) + 1;
        _layoutVersion++;
        return _columns.RowHeaderWidth != before;
    }

    // Measured, because how ScrollViewer's headers share its viewport is not documented.
    private void MeasureInsets()
    {
        if (_content.XamlRoot is null)
        {
            return;
        }
        try
        {
            var origin = _content.TransformToVisual(_scroller).TransformPoint(new Point(_scroller.HorizontalOffset, _scroller.VerticalOffset));
            var headerBottom = _header.TransformToVisual(_scroller).TransformPoint(default).Y + _header.ActualHeight;
            var frozenRight = _frozenContent.TransformToVisual(_scroller).TransformPoint(default).X + _frozenContent.ActualWidth;
            _insetTop = Math.Max(Math.Max(0, origin.Y), headerBottom);
            _insetLeft = Math.Max(Math.Max(0, origin.X), frozenRight);
        }
        catch (ArgumentException)
        {
        }
        Follow(_viewX, _viewY);
    }

    // The content area in view, in content coordinates.
    internal Rect VisibleArea() => new(
        _viewX,
        _viewY,
        Math.Max(0, _scroller.ViewportWidth - _insetLeft),
        Math.Max(0, _scroller.ViewportHeight - _insetTop));

    internal void ScrollTo(double x, double y)
    {
        StopGlide();
        MoveView(x, y);
    }

    // Leaves a sideways turn on its way, for the turn itself and for a row held in place under it.
    private void MoveView(double x, double y)
    {
        x = Math.Clamp(x, 0, Math.Max(0, _scroller.ScrollableWidth));
        y = Math.Clamp(y, 0, Math.Max(0, _scroller.ScrollableHeight));
        _held = null;
        Follow(x, y);
        // Wrapped rows measured on the way in may have moved the offset; this call hands it over itself.
        _held = null;
        _unsynced = false;
        _scroller.ChangeView(_viewX, _viewY, null, true);
    }

    private void Follow(double x, double y)
    {
        if (x != _viewX || y != _viewY)
        {
            ClearCellTip();
        }
        // Not for the part of a pixel by which the ScrollViewer rounds the offset that brought the cell into view.
        if (Math.Abs(x - _viewX) >= 1 || Math.Abs(y - _viewY) >= 1)
        {
            CloseRefusal();
        }
        _viewX = x;
        _viewY = y;
        var visible = VisibleArea();
        var rows = (0, -1);
        if (RowCount > 0 && visible.Height > 0)
        {
            if (_heights is null)
            {
                var first = Math.Clamp((int)Math.Floor(y / _rowHeight), 0, RowCount - 1);
                var last = Math.Clamp((int)Math.Ceiling((y + visible.Height) / _rowHeight) - 1, first, RowCount - 1);
                rows = (first, last);
            }
            else
            {
                rows = MeasureWindow(visible.Height);
                if (_content.Height != TotalHeight)
                {
                    UpdateExtent();
                }
                if (_viewY != y)
                {
                    KeepOffset(y);
                }
            }
        }
        var origin = Math.Floor(_viewY / OriginStep) * OriginStep;
        var originMoved = origin != _originY;
        if (originMoved)
        {
            _originY = origin;
            Canvas.SetTop(_window, origin);
            Canvas.SetTop(_frozenWindow, origin);
        }
        var columns = _columns.ScrollRange(x, visible.Width);
        if (columns != _columnWindow)
        {
            _columnWindow = columns;
            _header.InvalidateMeasure();
            foreach (var (_, row) in _rowsLayout.Realized)
            {
                ((DrawnRow)row).Invalidate();
            }
        }
        if (rows != _rowWindow || originMoved || _rowsMoved)
        {
            _rowsMoved = false;
            _rowWindow = rows;
            UpdateSelectionBoxes();
            UpdateFocusBox();
        }
        _rows.InvalidateMeasure();
        _frozenRows.InvalidateMeasure();
    }

    private void InvalidateRows()
    {
        foreach (var (_, row) in _rowsLayout.Realized)
        {
            ((DrawnRow)row).Invalidate();
        }
        foreach (var (_, row) in _frozenRowsLayout.Realized)
        {
            ((DrawnRow)row).Invalidate();
        }
        _rows.InvalidateMeasure();
        _frozenRows.InvalidateMeasure();
        _header.InvalidateMeasure();
    }

    // After a lost device, outside the layout pass that found it.
    private void QueueRedraw()
    {
        if (_redrawQueued)
        {
            return;
        }
        _redrawQueued = true;
        DispatcherQueue.TryEnqueueUi(DispatcherQueuePriority.Normal, () =>
        {
            _redrawQueued = false;
            InvalidateRows();
        });
    }
}

// What the grid has done, for the gate and the tests.
internal sealed class GridCounters
{
    public LayoutCounters Layout { get; } = new();

    public LayoutCounters FrozenLayout { get; } = new();

    public long RowsDrawn;
    public long CellsBound;
    public double DrawMilliseconds;

    // Inside DrawMilliseconds: making text layouts, and the surfaces' BeginDraw and EndDraw.
    public double LayoutMilliseconds;
    public double SurfaceMilliseconds;

    public void Reset()
    {
        Layout.Reset();
        FrozenLayout.Reset();
        RowsDrawn = 0;
        CellsBound = 0;
        DrawMilliseconds = 0;
        LayoutMilliseconds = 0;
        SurfaceMilliseconds = 0;
    }
}

// The brushes of the grid's XAML parts. Their colors change in place with the theme, so every element follows.
internal sealed class GridBrushes
{
    public SolidColorBrush Background { get; } = new();

    public SolidColorBrush Clear { get; } = new(Microsoft.UI.Colors.Transparent);

    public SolidColorBrush HeaderBackground { get; } = new();

    public SolidColorBrush HeaderHover { get; } = new();

    public SolidColorBrush HeaderPressed { get; } = new();

    public SolidColorBrush HeaderText { get; } = new();

    public SolidColorBrush Divider { get; } = new();

    public SolidColorBrush Selection { get; } = new();

    public SolidColorBrush Focus { get; } = new();

    public void Apply(GridColors colors)
    {
        Background.Color = colors.Background;
        HeaderBackground.Color = colors.HeaderBackground;
        HeaderHover.Color = colors.HeaderHover;
        HeaderPressed.Color = colors.HeaderPressed;
        HeaderText.Color = colors.HeaderText;
        Divider.Color = colors.Divider;
        Selection.Color = colors.Selection;
        Focus.Color = colors.Focus;
    }
}

// A pane's canvas the size of the whole table. Point queries from UIA reach the drawn cells through its peer.
internal sealed partial class PaneContent(DataGridView grid, bool frozen) : Canvas
{
    public bool IsFrozen => frozen;

    protected override AutomationPeer OnCreateAutomationPeer() => new PaneAutomationPeer(this, grid);
}
