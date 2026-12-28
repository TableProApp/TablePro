using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Markup;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.XamlTypeInfo;
using TablePro.Graphics;
using Windows.Graphics;

namespace TablePro.Testing;

// One WinUI app per test run, on an STA thread of its own, in the gate's 1440 x 900 window.
internal static class WinUiApp
{
    private static readonly Lazy<Task<DispatcherQueue>> s_queue = new(StartAsync);
    private static readonly TaskCompletionSource s_desktopTaken = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private static Mutex? s_desktop;

    public static Window Window { get; private set; } = null!;

    // What XAML raised on the UI thread during the test, which would otherwise end the process.
    public static List<string> Unhandled { get; } = [];

    // Where the first exception of a test leaves a minidump; none is written with no folder.
    public static string? DumpFolder { get; set; } = Environment.GetEnvironmentVariable("TABLEPRO_CRASH_DUMPS");

    public static async Task RunAsync(Func<Task> body)
    {
        var started = s_queue.Value;
        // Waiting for the other WinUI test process to end is not a WinUI start that hung.
        await s_desktopTaken.Task.WaitAsync(TimeSpan.FromMinutes(5));
        var queue = await started.WaitAsync(TimeSpan.FromSeconds(90));
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        queue.TryEnqueue(async () =>
        {
            try
            {
                Unhandled.Clear();
                await body();
                if (Unhandled.Count > 0)
                {
                    throw new InvalidOperationException(
                        $"XAML raised unhandled exceptions: {Unhandled.Count}\n{string.Join("\n\n", Unhandled)}");
                }
                done.SetResult();
            }
            catch (Exception ex)
            {
                done.SetException(ex);
            }
        });
        await done.Task.WaitAsync(TimeSpan.FromMinutes(5));
    }

    public static Task NextFrameAsync()
    {
        var tcs = new TaskCompletionSource();
        EventHandler<object>? handler = null;
        handler = (_, _) =>
        {
            CompositionTarget.Rendering -= handler;
            tcs.TrySetResult();
        };
        CompositionTarget.Rendering += handler;
        return tcs.Task;
    }

    private static Task<DispatcherQueue> StartAsync()
    {
        var ready = new TaskCompletionSource<DispatcherQueue>(TaskCreationOptions.RunContinuationsAsynchronously);
        var thread = new Thread(() =>
        {
            try
            {
                TakeDesktop();
                s_desktopTaken.TrySetResult();
                WinRT.ComWrappersSupport.InitializeComWrappers();
                Application.Start(callback =>
                {
                    var queue = DispatcherQueue.GetForCurrentThread();
                    queue.WatchShutdown();
                    SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(queue));
                    _ = new TestApp(window =>
                    {
                        Window = window;
                        ready.TrySetResult(queue);
                    }, error => ready.TrySetException(error));
                });
            }
            catch (Exception ex)
            {
                s_desktopTaken.TrySetResult();
                ready.TrySetException(ex);
            }
        })
        {
            IsBackground = true,
            Name = "WinUI",
        };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
        return ready.Task;
    }

    // dotnet test runs the editor and grid test processes at once, and each window took the other's activation.
    private static void TakeDesktop()
    {
        s_desktop = new Mutex(false, @"Local\TablePro.WinUiTests");
        try
        {
            s_desktop.WaitOne();
        }
        catch (AbandonedMutexException)
        {
            // The process that held it ended, which hands it to this one.
        }
    }
}

// An app with no XAML files, so the WinUI controls' types come from their own metadata provider.
internal sealed partial class TestApp : Application, IXamlMetadataProvider
{
    private readonly XamlControlsXamlMetaDataProvider _provider;
    private readonly Action<Window> _ready;
    private readonly Action<Exception> _failed;

    public TestApp(Action<Window> ready, Action<Exception> failed)
    {
        _ready = ready;
        _failed = failed;
        XamlControlsXamlMetaDataProvider.Initialize();
        _provider = new XamlControlsXamlMetaDataProvider();
        UnhandledException += (_, e) =>
        {
            e.Handled = true;
            // The managed stack below ends at the message loop when WinUI raises the exception in native code.
            var dump = WinUiApp.Unhandled.Count == 0 ? CrashDump.Write(WinUiApp.DumpFolder) : null;
            // An exception from XAML itself has no stack of its own; this one says what ran when XAML raised it.
            WinUiApp.Unhandled.Add(
                $"{e.Message}\n0x{e.Exception.HResult:X8} {e.Exception}\nRaised at:\n{Environment.StackTrace}"
                + (dump is null ? string.Empty : $"\n{dump}"));
        };
    }

    public IXamlType GetXamlType(Type type) => _provider.GetXamlType(type);

    public IXamlType GetXamlType(string fullName) => _provider.GetXamlType(fullName);

    public XmlnsDefinition[] GetXmlnsDefinitions() => _provider.GetXmlnsDefinitions();

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        try
        {
            Resources.MergedDictionaries.Add(new XamlControlsResources());
            var window = new Window { Title = typeof(TestApp).Assembly.GetName().Name ?? nameof(TestApp) };
            window.AppWindow.MoveAndResize(new RectInt32(40, 40, 1440, 900));
            window.Activate();
            _ready(window);
        }
        catch (Exception ex)
        {
            _failed(ex);
        }
    }
}
