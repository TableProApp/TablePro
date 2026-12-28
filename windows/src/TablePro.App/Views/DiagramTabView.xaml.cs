using System.Runtime.InteropServices.WindowsRuntime;
using System.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.DataGrid;
using TablePro.Editor;
using TablePro.Graphics;
using TablePro.Interop;

namespace TablePro.App.Views;

// A schema's ER diagram: the core reads, lays out and places the tables (core ADR 0130); this draws them as cards and
// lines in a ScrollViewer that pans and zooms, and exports them (docs/decisions/0049-er-diagram.md).
public sealed partial class DiagramTabView : UserControl, IPaneContent, IDiagramTabView
{
    // DirectManipulation zooms no lower, so Best Fit stops here where the core would go on to 2%.
    private const double LowestZoom = 0.1;

    private readonly DiagramTab _model;
    private readonly SessionShare<DatabaseSession> _share;
    private readonly ConnectionContext _connectionContext;
    private readonly DiagramSurface _surface = new() { TabFocusNavigation = KeyboardNavigationMode.Once };
    private readonly DiagramText _text = new();
    private readonly SolidColorBrush _canvasBrush = new();
    private readonly SolidColorBrush _cardBrush = new();
    private readonly SolidColorBrush _headerBrush = new();
    private readonly SolidColorBrush _borderBrush = new();
    private readonly SolidColorBrush _textBrush = new();
    private readonly SolidColorBrush _dimBrush = new();
    private readonly SolidColorBrush _lineBrush = new();
    private readonly SolidColorBrush _accentBrush = new();
    private readonly SolidColorBrush _highlightBrush = new();
    private bool _changedDuringRead;

    internal DiagramTabView(
        SessionShare<DatabaseSession> share,
        ConnectionContext connectionContext,
        string? schema,
        IReadOnlyDictionary<string, DiagramPoint>? places)
    {
        _share = share;
        _connectionContext = connectionContext;
        InitializeComponent();
        Title = schema is null ? Strings.Get("DiagramTitle") : Strings.Format("DiagramTitleSchema", schema);
        _model = new DiagramTab(new CoreTabSession(share), this, schema, Title) { Places = places };
        _model.StateChanged += (_, _) =>
        {
            ShowRunning();
            StateChanged?.Invoke(this, EventArgs.Empty);
        };
        HeaderText.Text = Title;
        _surface.Background = _canvasBrush;
        AutomationProperties.SetAutomationId(_surface, "DiagramSurface");
        AutomationProperties.SetName(
            _surface,
            schema is null ? Strings.Get("DiagramSurfaceName") : Strings.Format("DiagramSurfaceNameSchema", schema));
        Scroller.Content = _surface;
        Scroller.ViewChanged += OnViewChanged;
        Scroller.SizeChanged += (_, _) => OpenAtItsZoom();
        AttachSurfaceInput();
        Loaded += (_, _) => ApplyColors();
        ActualThemeChanged += (_, _) => DispatcherQueue.TryEnqueueUi(ApplyColors);
        ShowZoom();
    }

    public event EventHandler? StateChanged;

    public SessionShare<DatabaseSession>? Share => _share;

    public string ConnectionName => _connectionContext.Name;

    public string EngineId => _connectionContext.EngineId;

    public string? ConnectionColor => _connectionContext.Color;

    public string? ConnectionDatabase => _connectionContext.Database;

    // The workspace holding the tab opens the table, or its structure.
    public event EventHandler<TableName>? OpenTableRequested;

    public event EventHandler<TableName>? ShowStructureRequested;

    public string Title { get; }

    public string? Schema => _model.Schema;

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

    public bool Shows(string? schema) => string.Equals(_model.Schema, schema, StringComparison.Ordinal);

    public async void Load() => await _model.LoadAsync().ConfigureAwait(true);

    // Run reads the tables again, as Refresh does.
    public void Run() => Load();

    public void Stop() => _model.Stop();

    public void FocusContent()
    {
        if (Scroller.Visibility == Visibility.Visible && _cards.Count > 0)
        {
            _cards[_selected ?? 0].View.Focus(FocusState.Programmatic);
        }
        else if (EmptyPanel.Visibility == Visibility.Visible)
        {
            TryAgainButton.Focus(FocusState.Programmatic);
        }
        else if (ReadingPanel.Visibility == Visibility.Visible)
        {
            StopReadingButton.Focus(FocusState.Programmatic);
        }
    }

    public SessionTab Snapshot() => _model.Snapshot();

    public SessionTab WithPendingWork(SessionTab snapshot) => _model.WithPendingWork(snapshot);

    public Task<bool> ConfirmCloseAsync(bool offerSave) => _model.ConfirmCloseAsync(offerSave);

    public Task CloseAsync()
    {
        _layout?.Dispose();
        _layout = null;
        return _model.CloseAsync();
    }

    // A table of the schema changed elsewhere, so the diagram may be out of date; the bar offers to read it again.
    internal void MarkOutdated()
    {
        if (_model.IsRunning)
        {
            _changedDuringRead = true;
        }
        else if (_layout is not null)
        {
            Open(OutdatedBar);
        }
    }

    void IDiagramTabView.ShowReading(DiagramReadProgress progress)
    {
        var text = progress.Total <= 0
            ? Strings.Get("DiagramReadingList")
            : Strings.Plural("DiagramReadingTables", progress.Total, progress.Done, progress.Total);
        if (_layout is null)
        {
            Show(ReadingPanel);
            ReadingPanelText.Text = text;
            ReadingProgress.IsIndeterminate = progress.Total <= 0;
            ReadingProgress.Maximum = Math.Max(1, progress.Total);
            ReadingProgress.Value = Math.Min(progress.Done, progress.Total);
        }
        else
        {
            ReadingText.Text = text;
            ReadingText.Visibility = Visibility.Visible;
        }
    }

    void IDiagramTabView.ShowDiagram(SchemaDiagram diagram)
    {
        var hadFocus = HoldsFocus();
        Close(MessageBar);
        if (_changedDuringRead)
        {
            Open(OutdatedBar);
        }
        else
        {
            Close(OutdatedBar);
        }

        _changedDuringRead = false;
        Build(diagram);
        if (diagram.Tables.Count == 0)
        {
            EmptyTitle.Text = Strings.Get("DiagramEmptyTitle");
            EmptyText.Text = Strings.Get("DiagramEmptyText");
            Show(EmptyPanel);
        }
        else
        {
            Show(Scroller);
        }

        if (hadFocus)
        {
            FocusContent();
        }

        ShowCommands();
        Announce(Strings.Plural("DiagramDrew", diagram.Tables.Count, diagram.Tables.Count));
    }

    void IDiagramTabView.ShowStopped()
    {
        _changedDuringRead = false;
        if (_layout is null)
        {
            EmptyTitle.Text = Strings.Get("DiagramStoppedTitle");
            EmptyText.Text = Strings.Get("DiagramStoppedText");
            Show(EmptyPanel);
        }

        ShowCommands();
    }

    // A failed refresh keeps the diagram on screen under the reason, as a stale page does.
    void IDiagramTabView.ShowFailure(CoreError failure)
    {
        _changedDuringRead = false;
        if (_layout is null)
        {
            EmptyTitle.Text = Strings.Get("DiagramFailedTitle");
            EmptyText.Text = Strings.Error(failure);
            Show(EmptyPanel);
        }
        else
        {
            MessageBar.Severity = InfoBarSeverity.Error;
            MessageBar.Title = Strings.Get("DiagramFailedTitle");
            MessageBar.Message = Strings.Error(failure);
            Open(MessageBar);
        }

        ShowCommands();
    }

    private void Show(FrameworkElement page)
    {
        foreach (var other in new FrameworkElement[] { Scroller, ReadingPanel, EmptyPanel })
        {
            other.Visibility = ReferenceEquals(other, page) ? Visibility.Visible : Visibility.Collapsed;
        }
    }

    // Refresh turns into Stop while a read runs, so the keyboard finds one of them in the same place.
    private void ShowRunning()
    {
        var running = _model.IsRunning;
        RefreshButton.Visibility = running ? Visibility.Collapsed : Visibility.Visible;
        StopButton.Visibility = running ? Visibility.Visible : Visibility.Collapsed;
        if (!running)
        {
            ReadingText.Visibility = Visibility.Collapsed;
        }

        TryAgainButton.IsEnabled = !running;
    }

    private void ShowCommands()
    {
        var shown = _layout is not null && _cards.Count > 0;
        ExportButton.IsEnabled = shown;
        ResetLayoutButton.IsEnabled = shown;
        ZoomFitButton.IsEnabled = shown;
        ZoomResetButton.IsEnabled = shown;
        ShowZoom();
    }

    private void ShowZoom()
    {
        var shown = _layout is not null && _cards.Count > 0;
        var zoom = Scroller.ZoomFactor;
        ZoomResetButton.Label = Strings.Format("DiagramZoomPercent", DiagramGeometry.ZoomPercent(zoom));
        ZoomOutButton.IsEnabled = shown && zoom > LowestZoom + 0.001;
        ZoomInButton.IsEnabled = shown && zoom < DiagramGeometry.MaxZoom - 0.001;
    }

    private static void Open(InfoBar bar)
    {
        bar.Visibility = Visibility.Visible;
        bar.IsOpen = true;
    }

    // A closed InfoBar keeps its margin, so the bar is collapsed while it is closed.
    private static void Close(InfoBar bar)
    {
        bar.IsOpen = false;
        bar.Visibility = Visibility.Collapsed;
    }

    private void OnOutdatedBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        OutdatedBar.Visibility = Visibility.Collapsed;

    private void OnMessageBarClosed(InfoBar sender, InfoBarClosedEventArgs args) =>
        MessageBar.Visibility = Visibility.Collapsed;

    private void OnRefresh(object sender, RoutedEventArgs e)
    {
        Close(OutdatedBar);
        Load();
    }

    private void OnStop(object sender, RoutedEventArgs e) => _model.Stop();

    private bool HoldsFocus() =>
        XamlRoot is { } root
        && FocusManager.GetFocusedElement(root) is DependencyObject focused
        && IsInside(focused);

    private bool IsInside(DependencyObject element)
    {
        for (var at = element; at is not null; at = VisualTreeHelper.GetParent(at))
        {
            if (ReferenceEquals(at, this))
            {
                return true;
            }
        }

        return false;
    }

    // Narrator says it whether or not the tab has focus, as a read ends while the user reads elsewhere.
    private void Announce(string message) =>
        (FrameworkElementAutomationPeer.FromElement(this) ?? FrameworkElementAutomationPeer.CreatePeerForElement(this))
            ?.RaiseNotificationEvent(
                AutomationNotificationKind.ActionCompleted,
                AutomationNotificationProcessing.ImportantMostRecent,
                message,
                "TableProDiagramRead");

    private async void OnExportPng(object sender, RoutedEventArgs e)
    {
        if (_layout is null || XamlRoot is not { } root)
        {
            return;
        }

        var path = await PickExportFileAsync(root, "png", "PNG", ".png");
        if (path is null)
        {
            return;
        }

        var bounds = _layout.Bounds;
        var scale = DiagramGeometry.PngScale(bounds.Width, bounds.Height);
        var saved = (_surface.Width, _surface.Height, Scroller.ChangeView(null, null, 1f));
        _surface.Width = bounds.Width;
        _surface.Height = bounds.Height;
        _surface.UpdateLayout();
        var rtb = new Microsoft.UI.Xaml.Media.Imaging.RenderTargetBitmap();
        await rtb.RenderAsync(_surface, (int)Math.Ceiling(bounds.Width * scale), (int)Math.Ceiling(bounds.Height * scale));
        _surface.Width = saved.Width;
        _surface.Height = saved.Height;
        var pixels = await rtb.GetPixelsAsync();
        using var stream = new Windows.Storage.Streams.InMemoryRandomAccessStream();
        var encoder = await Windows.Graphics.Imaging.BitmapEncoder.CreateAsync(
            Windows.Graphics.Imaging.BitmapEncoder.PngEncoderId, stream);
        encoder.SetPixelData(
            Windows.Graphics.Imaging.BitmapPixelFormat.Bgra8,
            Windows.Graphics.Imaging.BitmapAlphaMode.Premultiplied,
            (uint)rtb.PixelWidth, (uint)rtb.PixelHeight,
            96 * scale, 96 * scale,
            pixels.ToArray());
        await encoder.FlushAsync();
        await SaveExportAsync(path, StreamToBytes(stream));
    }

    private async void OnExportSvg(object sender, RoutedEventArgs e)
    {
        if (_layout is not { } layout || _diagram is null || XamlRoot is not { } root)
        {
            return;
        }

        var path = await PickExportFileAsync(root, "svg", "SVG", ".svg");
        if (path is null)
        {
            return;
        }

        var picture = TakePicture(layout);
        await SaveExportAsync(path, Encoding.UTF8.GetBytes(DiagramSvg.Write(picture)));
    }

    private async Task SaveExportAsync(string path, byte[] bytes)
    {
        try
        {
            await Task.Run(() => HeldFile.Retry(() => File.WriteAllBytes(path, bytes)));
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            await FileDialogs.ShowSaveFailedAsync(this, path, exception.Message);
        }
    }

    private async Task<string?> PickExportFileAsync(XamlRoot root, string extension, string filterName, string filterExt)
    {
        var picker = new FileSavePicker(root.ContentIslandEnvironment.AppWindowId)
        {
            SuggestedStartLocation = PickerLocationId.DocumentsLibrary,
            SuggestedFileName = DiagramGeometry.FileName(_model.Schema, extension),
        };
        picker.FileTypeChoices.Add(filterName, [filterExt]);
        var result = await picker.PickSaveFileAsync();
        return result?.Path;
    }

    private static byte[] StreamToBytes(Windows.Storage.Streams.InMemoryRandomAccessStream stream)
    {
        using var reader = new Windows.Storage.Streams.DataReader(stream.GetInputStreamAt(0));
        var bytes = new byte[stream.Size];
        reader.LoadAsync((uint)stream.Size).AsTask().GetAwaiter().GetResult();
        reader.ReadBytes(bytes);
        return bytes;
    }

    private DiagramPicture TakePicture(DiagramLayout layout)
    {
        var cards = layout.Cards();
        var edges = layout.Edges();
        var colors = Colors();
        var edgePictures = new List<DiagramEdgePicture>();
        for (var at = 0; at < edges.Count && at < _diagram!.Relations.Count; at++)
        {
            var relation = _diagram.Relations[at];
            var marks = DiagramMarks.Of(edges[at], relation.Optional, relation.Unique);
            var selected = _selected is { } sel && (relation.From == sel || relation.To == sel);
            edgePictures.Add(new DiagramEdgePicture(edges[at], marks, selected));
        }

        var cardPictures = new List<DiagramCardPicture>();
        for (var at = 0; at < cards.Count && at < _labels.Count; at++)
        {
            var label = _labels[at];
            var highlighted = _selected == at ? [] : (_selected is { } sel ? HighlightedRows(at, sel) : []);
            cardPictures.Add(new DiagramCardPicture(
                cards[at],
                label.Header,
                label.Layout.NameX,
                [.. label.Rows.Select(row => new DiagramRowPicture(row.Badge, row.Name, row.TypeName))],
                highlighted,
                _selected == at));
        }

        var headerWeight = (int)Microsoft.UI.Text.FontWeights.SemiBold.Weight;
        var badgeWeight = (int)Microsoft.UI.Text.FontWeights.Bold.Weight;
        var fonts = new DiagramFonts("Segoe UI", DiagramText.FontSize, DiagramText.BadgeSize, headerWeight, badgeWeight);
        return new DiagramPicture(
            layout.Bounds,
            edgePictures,
            cardPictures,
            colors,
            fonts,
            _text.Metrics.PadX,
            Title);
    }

    private int[] HighlightedRows(int table, int selected)
    {
        if (_diagram is not { } diagram)
        {
            return [];
        }

        return [.. diagram.KeyRows(selected).Where(kr => kr.Table == table).Select(kr => kr.Row)];
    }

    // Every fill is opaque over the window's background, so a line that runs under a card is hidden.
    private void ApplyColors()
    {
        var colors = Colors();
        _canvasBrush.Color = ColorOf(colors.Background);
        _cardBrush.Color = ColorOf(colors.Card);
        _headerBrush.Color = ColorOf(colors.Header);
        _borderBrush.Color = ColorOf(colors.Border);
        _textBrush.Color = ColorOf(colors.Text);
        _dimBrush.Color = ColorOf(colors.DimText);
        _lineBrush.Color = ColorOf(colors.Line);
        _accentBrush.Color = ColorOf(colors.Accent);
        _highlightBrush.Color = ColorOf(colors.Highlight);
    }

    private DiagramColors Colors()
    {
        static uint Of(Border probe) => probe.Background is SolidColorBrush brush ? Argb(brush.Color) : 0xFF808080;
        return DiagramColors.FromTheme(
            Of(WindowProbe), Of(CardProbe), Of(TextProbe), Of(DimTextProbe), Of(BorderProbe), Of(AccentProbe));
    }

    private static uint Argb(Windows.UI.Color color) =>
        ((uint)color.A << 24) | ((uint)color.R << 16) | ((uint)color.G << 8) | color.B;

    private static Windows.UI.Color ColorOf(uint argb) =>
        Windows.UI.Color.FromArgb((byte)(argb >> 24), (byte)(argb >> 16), (byte)(argb >> 8), (byte)argb);
}
