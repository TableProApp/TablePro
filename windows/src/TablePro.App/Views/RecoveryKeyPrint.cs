using System.Globalization;
using System.Runtime.InteropServices;
using Microsoft.UI;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Text;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Printing;
using TablePro.App.Services;
using TablePro.Graphics;
using Windows.Graphics.Printing;

namespace TablePro.App.Views;

public enum PrintStart
{
    Shown,

    // A job still runs: Windows may be sending the last one's pages after its dialog closed.
    Busy,
    Failed,
}

// The recovery key on paper, as core ADR 0056 and docs/decisions/0044-printing-the-recovery-key.md have it.
internal sealed class RecoveryKeyPrint
{
    private const double PageMargin = 48;

    // One job at a time; it stays reachable until its task completes, and holds the key only until then.
    private static RecoveryKeyPrint? _job;

    private readonly IReadOnlyList<string> _groups;
    private readonly DateTimeOffset _printed;
    private readonly DispatcherQueue _queue;
    private readonly PrintDocument _document = new();
    private readonly IPrintDocumentSource _source;
    private readonly TaskCompletionSource _ended = new(TaskCreationOptions.RunContinuationsAsynchronously);
    // Read here, since Windows asks for the task on a thread of its own.
    private readonly string _title = Strings.Get("KeysPrintTitle");
    private PrintManager? _manager;
    private UIElement? _page;

    private RecoveryKeyPrint(IReadOnlyList<string> groups, DateTimeOffset printed, DispatcherQueue queue)
    {
        _groups = groups;
        _printed = printed;
        _queue = queue;
        _source = _document.DocumentSource;
        _document.Paginate += OnPaginate;
        _document.GetPreviewPage += OnPreviewPage;
        _document.AddPages += OnAddPages;
    }

    public static bool IsSupported => PrintManager.IsSupported();

    public static Task Running => _job?._ended.Task ?? Task.CompletedTask;

    public static async Task<PrintStart> ShowAsync(FrameworkElement owner, IReadOnlyList<string> groups)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(groups);
        if (_job is not null)
        {
            return PrintStart.Busy;
        }

        if (owner.XamlRoot is not { } root || !IsSupported)
        {
            return PrintStart.Failed;
        }

        var window = Win32Interop.GetWindowFromWindowId(root.ContentIslandEnvironment.AppWindowId);
        var job = new RecoveryKeyPrint([.. groups], DateTimeOffset.Now, owner.DispatcherQueue)
        {
            _manager = PrintManagerInterop.GetForWindow(window),
        };
        job._manager.PrintTaskRequested += job.OnTaskRequested;
        _job = job;
        bool shown;
        try
        {
            shown = await PrintManagerInterop.ShowPrintUIForWindowAsync(window);
        }
        catch (COMException)
        {
            shown = false;
        }

        // A dialog that never opened leaves no task whose completion would end the job.
        if (!shown)
        {
            job.End();
        }

        return shown ? PrintStart.Shown : PrintStart.Failed;
    }

    private void OnTaskRequested(PrintManager sender, PrintTaskRequestedEventArgs args)
    {
        var task = args.Request.CreatePrintTask(_title, source => source.SetSource(_source));
        // Completed comes on a thread of the print system's; the document is the UI thread's.
        task.Completed += (_, _) => _queue.TryEnqueueUi(End);
    }

    private void End()
    {
        if (_manager is { } manager)
        {
            manager.PrintTaskRequested -= OnTaskRequested;
            _manager = null;
        }

        _document.Paginate -= OnPaginate;
        _document.GetPreviewPage -= OnPreviewPage;
        _document.AddPages -= OnAddPages;
        _page = null;
        if (ReferenceEquals(_job, this))
        {
            _job = null;
        }

        _ended.TrySetResult();
    }

    private void OnPaginate(object sender, PaginateEventArgs args)
    {
        var page = args.PrintTaskOptions.GetPageDescription(0);
        _page = Page(page);
        _document.SetPreviewPageCount(1, PreviewPageCountType.Final);
    }

    private void OnPreviewPage(object sender, GetPreviewPageEventArgs args)
    {
        if (_page is { } page)
        {
            _document.SetPreviewPage(args.PageNumber, page);
        }
    }

    private void OnAddPages(object sender, AddPagesEventArgs args)
    {
        if (_page is { } page)
        {
            _document.AddPage(page);
        }

        _document.AddPagesComplete();
    }

    // Black on white whatever the app's theme, inside what the printer can reach.
    private Grid Page(PrintPageDescription description)
    {
        var area = description.ImageableRect;
        var ink = new SolidColorBrush(Colors.Black);
        var body = new StackPanel
        {
            Spacing = 20,
            Margin = new Thickness(area.X + PageMargin, area.Y + PageMargin, 0, 0),
            Width = Math.Max(0, area.Width - (2 * PageMargin)),
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
        };
        body.Children.Add(new TextBlock
        {
            Text = _title,
            FontSize = 24,
            FontWeight = FontWeights.SemiBold,
            Foreground = ink,
        });
        body.Children.Add(new TextBlock
        {
            Text = _printed.ToString("D", CultureInfo.CurrentCulture),
            Foreground = new SolidColorBrush(Colors.DimGray),
        });
        var groups = KeyDialogs.KeyGroups(_groups);
        foreach (var cell in groups.Children.OfType<TextBlock>())
        {
            cell.Foreground = ink;
            cell.FontSize = 16;
        }

        body.Children.Add(groups);
        body.Children.Add(new TextBlock
        {
            Text = Strings.Get("KeysPrintNote"),
            TextWrapping = TextWrapping.Wrap,
            Foreground = ink,
        });
        var sheet = new Grid
        {
            Width = description.PageSize.Width,
            Height = description.PageSize.Height,
            Background = new SolidColorBrush(Colors.White),
            RequestedTheme = ElementTheme.Light,
        };
        AutomationProperties.SetName(sheet, _title);
        sheet.Children.Add(body);
        return sheet;
    }
}
