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
        if (string.IsNullOrEmpty(folder))
        {
            return null;
        }
        try
        {
            Directory.CreateDirectory(folder);
            using var process = Process.GetCurrentProcess();
            var path = Path.Combine(folder, $"{process.ProcessName}-{process.Id}-{++s_written}.dmp");
            using var file = File.Create(path);
            return MiniDumpWriteDump(process.Handle, (uint)process.Id, file.SafeFileHandle, Kind, 0, 0, 0)
                ? $"Dump: {path}"
                : $"No dump: 0x{Marshal.GetLastPInvokeError():X8}";
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return $"No dump: {exception.Message}";
        }
    }

    [LibraryImport("dbghelp.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool MiniDumpWriteDump(
        nint process, uint processId, SafeHandle file, uint kind, nint exception, nint userStream, nint callback);
}
