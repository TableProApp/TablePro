using System.Runtime.InteropServices;

namespace TablePro.Testing;

// Another program with the clipboard open, as a clipboard manager or a remote desktop session has it for a moment.
internal sealed partial class HeldClipboard : IDisposable
{
    private readonly ManualResetEventSlim _release = new();
    private readonly Thread _thread;

    private HeldClipboard(ManualResetEventSlim opened)
    {
        _thread = new Thread(() =>
        {
            IsHeld = OpenClipboard(IntPtr.Zero);
            opened.Set();
            _release.Wait();
            if (IsHeld)
            {
                _ = CloseClipboard();
            }
        })
        {
            IsBackground = true,
            Name = "Clipboard holder",
        };
        _thread.Start();
    }

    public bool IsHeld { get; private set; }

    public static HeldClipboard Hold()
    {
        using var opened = new ManualResetEventSlim();
        var held = new HeldClipboard(opened);
        opened.Wait();
        return held;
    }

    public void Dispose()
    {
        _release.Set();
        _thread.Join();
        _release.Dispose();
    }

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool OpenClipboard(IntPtr owner);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool CloseClipboard();
}
