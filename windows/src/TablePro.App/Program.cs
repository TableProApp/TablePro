using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.Windows.AppLifecycle;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Graphics;

namespace TablePro.App;

// In place of the XAML compiler's Main, so a second launch on a data folder hands over before any window opens.
internal static class Program
{
    [STAThread]
    private static void Main()
    {
        WinRT.ComWrappersSupport.InitializeComWrappers();
        var starts = LaunchClaim.StartsHere(
            () => SingleInstance.FindOwner(InstanceKey.For(AppStorage.DataFolder)),
            SingleInstance.HandOver,
            CrashLog.Write);
        if (!starts)
        {
            return;
        }

        // Only the process that owns the data folder, so a launch that handed over is never started again.
        AppRestart.Register();

        AppInstance? current = null;
        Application.Start(_ =>
        {
            var queue = DispatcherQueue.GetForCurrentThread();
            queue.WatchShutdown();
            if (Try.Has("gcduring"))
            {
                queue.ShutdownStarting += (_, _) => new Thread(Try.CollectForever) { IsBackground = true }.Start();
            }
            SynchronizationContext.SetSynchronizationContext(new DispatcherQueueSynchronizationContext(queue));
            var app = new App();
            current = Listen(app, queue);
        });
        GC.KeepAlive(current);
        if (Try.Has("gcafter"))
        {
            Try.Collect();
        }
    }

    // Raised off the UI thread, when another launch on this data folder hands over, with the links and files it carries.
    private static AppInstance? Listen(App app, DispatcherQueue queue)
    {
        try
        {
            var current = AppInstance.GetCurrent();
            current.Activated += (_, activation) =>
            {
                var request = RequestOf(activation);
                queue.TryEnqueue(() => app.Activate(request));
            };
            return current;
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            return null;
        }
    }

    private static ActivationRequest RequestOf(AppActivationArguments activation)
    {
        try
        {
            return ActivationRequests.Of(activation);
        }
        catch (Exception exception)
        {
            CrashLog.Write(exception);
            return ActivationRequest.None;
        }
    }
}

internal static class Try
{
    private static readonly string Mode = Environment.GetEnvironmentVariable("TABLEPRO_TRY") ?? string.Empty;
    private static readonly List<Microsoft.UI.Xaml.XamlRoot> Kept = [];

    public static bool Has(string mode) => Mode.Contains(mode, StringComparison.Ordinal);

    public static void Keep(Microsoft.UI.Xaml.XamlRoot? root)
    {
        if (root is not null && Has("keep"))
        {
            Kept.Add(root);
        }
    }

    public static void Collect()
    {
        for (var i = 0; i < 3; i++)
        {
            GC.Collect();
            GC.WaitForPendingFinalizers();
        }
    }

    public static void CollectForever()
    {
        while (true)
        {
            Collect();
        }
    }
}
