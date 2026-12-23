using System.Diagnostics;
using System.Drawing;
using System.Runtime.InteropServices;

namespace TablePro.App.UITests;

// The top-level window that takes a click at a point, or the keys, and its process.
internal sealed record TopWindow(uint ProcessId, string Process, string Title, bool Showing)
{
    private static readonly string[] ShellHosts = ["SearchHost", "StartMenuExperienceHost", "ShellExperienceHost"];

    // Start, Search or a shell flyout on screen; the shell keeps its hidden ones as foreground windows too.
    public bool IsShellShowing => Showing && ShellHosts.Contains(Process, StringComparer.OrdinalIgnoreCase);

    public override string ToString() =>
        Title.Length > 0 ? $"\"{Title}\" of {Process} ({ProcessId})" : $"{Process} ({ProcessId})";
}

internal static partial class TopWindows
{
    private const uint RootAncestor = 2;
    private const int CloakedAttribute = 14;

    public static TopWindow At(Point point) =>
        Of(GetAncestor(WindowFromPoint(new NativePoint { X = point.X, Y = point.Y }), RootAncestor));

    public static TopWindow Foreground() => Of(GetForegroundWindow());

    private static TopWindow Of(IntPtr window)
    {
        if (window == IntPtr.Zero)
        {
            return new TopWindow(0, "no window", string.Empty, Showing: false);
        }

        _ = GetWindowThreadProcessId(window, out var process);
        var showing = IsWindowVisible(window) != 0 && !IsCloaked(window);
        return new TopWindow(process, ProcessName(process), Title(window), showing);
    }

    private static string ProcessName(uint process)
    {
        try
        {
            using var owner = Process.GetProcessById((int)process);
            return owner.ProcessName;
        }
        catch (ArgumentException)
        {
            return "an ended process";
        }
        catch (InvalidOperationException)
        {
            return "an ended process";
        }
    }

    // Physical pixels per effective one on the window's display.
    public static double ScaleOf(IntPtr window) => GetDpiForWindow(window) / 96.0;

    private static unsafe string Title(IntPtr window)
    {
        var buffer = stackalloc char[256];
        var length = GetWindowTextW(window, buffer, 256);
        return new string(buffer, 0, Math.Max(0, length));
    }

    private static bool IsCloaked(IntPtr window) =>
        DwmGetWindowAttribute(window, CloakedAttribute, out var cloaked, sizeof(int)) == 0 && cloaked != 0;

    [LibraryImport("user32.dll")]
    private static partial IntPtr WindowFromPoint(NativePoint point);

    [LibraryImport("user32.dll")]
    private static partial IntPtr GetAncestor(IntPtr window, uint flags);

    [LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(IntPtr window);

    [LibraryImport("user32.dll")]
    private static partial IntPtr GetForegroundWindow();

    [LibraryImport("user32.dll")]
    private static partial uint GetWindowThreadProcessId(IntPtr window, out uint process);

    [LibraryImport("user32.dll")]
    private static partial int IsWindowVisible(IntPtr window);

    [LibraryImport("user32.dll")]
    private static unsafe partial int GetWindowTextW(IntPtr window, char* buffer, int max);

    [LibraryImport("dwmapi.dll")]
    private static partial int DwmGetWindowAttribute(IntPtr window, int attribute, out int value, int size);

    [StructLayout(LayoutKind.Sequential)]
    private struct NativePoint
    {
        public int X;
        public int Y;
    }
}
