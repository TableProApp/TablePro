using System.Diagnostics;
using System.Runtime.InteropServices;

namespace TablePro.Testing;

// A minidump of this process, for the native stacks a managed exception does not carry.
internal static partial class CrashDump
{
    // MiniDumpWithUnloadedModules | WithIndirectlyReferencedMemory | WithProcessThreadData | WithThreadInfo
    private const uint Kind = 0x20 | 0x40 | 0x100 | 0x1000;

    private static int s_written;

    // Null with no folder, else what was written or why nothing was.
    public static string? Write(string? folder)
    {
        if (string.IsNullOrWhiteSpace(folder))
        {
            return null;
        }
        string? result = null;
        // From another thread, since MiniDumpWriteDump may not read the stack of the thread that calls it.
        var thread = new Thread(() =>
        {
            try
            {
                result = WriteTo(folder);
            }
            catch (Exception exception)
            {
                // The test's own failure is the one to report.
                result = $"No dump: {exception.Message}";
            }
        })
        {
            IsBackground = true,
        };
        thread.Start();
        // One dump at a time, as dbghelp asks; RunAsync's own limit covers one that never ends.
        thread.Join();
        return result;
    }

    private static string WriteTo(string folder)
    {
        Directory.CreateDirectory(folder);
        using var process = Process.GetCurrentProcess();
        var path = Path.Combine(folder, $"{process.ProcessName}-{process.Id}-{++s_written}.dmp");
        using var file = File.Create(path);
        return MiniDumpWriteDump(process.Handle, (uint)process.Id, file.SafeFileHandle, Kind, 0, 0, 0)
            ? $"Dump: {path}"
            : $"No dump: 0x{Marshal.GetLastPInvokeError():X8}";
    }

    [LibraryImport("dbghelp.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool MiniDumpWriteDump(
        nint process, uint processId, SafeHandle file, uint kind, nint exception, nint userStream, nint callback);
}
