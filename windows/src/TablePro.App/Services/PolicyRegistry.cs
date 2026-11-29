using System.Globalization;
using System.Runtime.InteropServices;
using System.Security;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// Read at launch and after each Group Policy apply; a value written another way waits for a launch (core ADR 0055).
internal sealed partial class PolicyRegistry : IDisposable
{
    private const int Attempts = 3;
    private const int FileNotFound = unchecked((int)0x80070002);

    private readonly Lock _gate = new();
    private readonly Action<ManagedPolicy> _report;
    private readonly AutoResetEvent _machine = new(false);
    private readonly AutoResetEvent _user = new(false);
    private readonly List<RegisteredWaitHandle> _waits = [];
    private readonly List<AutoResetEvent> _registered = [];
    private bool _disposed;

    private PolicyRegistry(Action<ManagedPolicy> report)
    {
        _report = report;
    }

    public static ManagedPolicy Read() =>
        ManagedPolicyReader.Read(
            [Hive.Open(Registry.LocalMachine), Hive.Open(Registry.CurrentUser)],
            (key, why) => CrashLog.Note("policy " + key, why));

    // `report` runs on a pool thread with the values read after Group Policy applied them.
    public static PolicyRegistry Watch(Action<ManagedPolicy> report)
    {
        ArgumentNullException.ThrowIfNull(report);
        var watch = new PolicyRegistry(report);
        foreach (var (applied, machine) in new[] { (watch._machine, true), (watch._user, false) })
        {
            if (!RegisterGPNotification(applied.SafeWaitHandle, machine))
            {
                var error = Marshal.GetLastPInvokeError().ToString(CultureInfo.InvariantCulture);
                CrashLog.Note("policy watch", "win32:" + error);
                continue;
            }

            watch._registered.Add(applied);
            watch._waits.Add(ThreadPool.RegisterWaitForSingleObject(
                applied, (_, _) => watch.Applied(), null, Timeout.Infinite, executeOnlyOnce: false));
        }

        return watch;
    }

    public void Dispose()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _disposed = true;
        }

        foreach (var applied in _registered)
        {
            UnregisterGPNotification(applied.SafeWaitHandle);
        }

        foreach (var wait in _waits)
        {
            using var stopped = new ManualResetEvent(false);
            if (wait.Unregister(stopped))
            {
                stopped.WaitOne();
            }
        }

        _machine.Dispose();
        _user.Dispose();
    }

    private void Applied()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _report(Read());
        }
    }

    [LibraryImport("userenv.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool RegisterGPNotification(
        SafeWaitHandle applied, [MarshalAs(UnmanagedType.Bool)] bool machine);

    [LibraryImport("userenv.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool UnregisterGPNotification(SafeWaitHandle applied);

    // Read whole at once, so a read never mixes values from before and after a change.
    private sealed class Hive : IPolicyHive
    {
        private readonly Dictionary<string, PolicyValue> _values = new(StringComparer.OrdinalIgnoreCase);
        private readonly Dictionary<string, List<PolicyValue>> _lists = new(StringComparer.OrdinalIgnoreCase);

        public bool Unreadable { get; private init; }

        // A key deleted while it is read is read again; one that keeps failing may hold the organization's policy.
        public static Hive Open(RegistryKey root)
        {
            for (var attempt = 1; ; attempt++)
            {
                try
                {
                    return Snapshot(root);
                }
                catch (Exception exception) when (exception is SecurityException or UnauthorizedAccessException)
                {
                    return new Hive { Unreadable = true };
                }
                catch (IOException) when (attempt < Attempts)
                {
                    // Read again: Group Policy deleted the key between listing and reading it.
                }
                catch (IOException)
                {
                    return new Hive { Unreadable = true };
                }
            }
        }

        public PolicyValue? Value(string name) => _values.GetValueOrDefault(name);

        public IReadOnlyList<PolicyValue>? List(string name) => _lists.GetValueOrDefault(name);

        private static Hive Snapshot(RegistryKey root)
        {
            using var key = root.OpenSubKey(ManagedPolicyReader.KeyPath);
            var hive = new Hive();
            if (key is null)
            {
                return hive;
            }

            foreach (var name in key.GetValueNames())
            {
                if (Of(key, name) is { } value)
                {
                    hive._values[name] = value;
                }
            }

            foreach (var name in key.GetSubKeyNames())
            {
                using var list = key.OpenSubKey(name);
                if (list is not null)
                {
                    // The key's default value is no list entry.
                    hive._lists[name] = [.. list.GetValueNames()
                        .Where(value => value.Length > 0)
                        .Select(value => Of(list, value))
                        .OfType<PolicyValue>()];
                }
            }

            return hive;
        }

        // Only a value deleted between listing and reading is gone; any other failure goes to Open's retry and refusal.
        private static PolicyValue? Of(RegistryKey key, string name)
        {
            try
            {
                var data = key.GetValue(name, null, RegistryValueOptions.DoNotExpandEnvironmentNames);
                return (key.GetValueKind(name), data) switch
                {
                    (_, null) => null,
                    (RegistryValueKind.String, string text) => new PolicyValue(PolicyValueKind.Text, text),
                    (RegistryValueKind.DWord, int number) => new PolicyValue(PolicyValueKind.DWord, Number: number),
                    _ => new PolicyValue(PolicyValueKind.Other),
                };
            }
            catch (IOException exception) when (exception.HResult == FileNotFound)
            {
                return null;
            }
        }
    }
}
