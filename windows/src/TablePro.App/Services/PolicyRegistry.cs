using System.Diagnostics;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Security;
using System.Security.AccessControl;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// An MDM's ADMX ingestion raises no Group Policy event, so the keys are watched with RegNotifyChangeKeyValue.
internal sealed partial class PolicyRegistry : IDisposable
{
    private const string SoftwarePath = "SOFTWARE";
    private const string PoliciesPath = @"SOFTWARE\Policies";
    private const string VendorPath = @"SOFTWARE\Policies\TablePro";
    private const int NotifyName = 0x1;
    private const int NotifyLastSet = 0x4;
    private const int NotifySecurity = 0x8;
    // Lets a pool thread arm the watch: without it the watch ends with the thread that asked for it.
    private const int NotifyThreadAgnostic = 0x10000000;
    private const int Attempts = 3;

    // Group Policy deletes a key's values before it writes them again, and half a list could force a provider.
    private static readonly TimeSpan Settle = TimeSpan.FromSeconds(2);
    private static readonly TimeSpan MostWait = TimeSpan.FromSeconds(10);

    private readonly Lock _gate = new();
    // One read at a time, apart from _gate, so a notification during a read still counts as a change.
    private readonly Lock _reading = new();
    private readonly Action<ManagedPolicy> _report;
    private readonly List<Watched> _watched = [];
    private readonly Timer _settle;
    private long _generation;
    private long? _pendingSince;
    private bool _disposed;

    private PolicyRegistry(Action<ManagedPolicy> report)
    {
        _report = report;
        _settle = new Timer(_ => Fire(), null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
    }

    public static ManagedPolicy Read() =>
        ManagedPolicyReader.Read(
            [Hive.Open(Registry.LocalMachine), Hive.Open(Registry.CurrentUser)],
            (key, why) => CrashLog.Note("policy " + key, why));

    // `report` runs on a pool thread once the writes under either hive's TablePro key settled.
    public static PolicyRegistry Watch(Action<ManagedPolicy> report)
    {
        ArgumentNullException.ThrowIfNull(report);
        var watch = new PolicyRegistry(report);
        foreach (var root in new[] { Registry.LocalMachine, Registry.CurrentUser })
        {
            watch._watched.Add(new Watched(root, watch.Changed));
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

        foreach (var watched in _watched)
        {
            watched.Dispose();
        }

        using var stopped = new ManualResetEvent(false);
        if (_settle.Dispose(stopped))
        {
            stopped.WaitOne();
        }
    }

    private void Changed()
    {
        lock (_gate)
        {
            if (_disposed)
            {
                return;
            }

            _generation++;
            _pendingSince ??= Stopwatch.GetTimestamp();
            var due = Stopwatch.GetElapsedTime(_pendingSince.Value) >= MostWait ? TimeSpan.Zero : Settle;
            _settle.Change(due, Timeout.InfiniteTimeSpan);
        }
    }

    // A read that a write overlapped is dropped: the write's own notification reads again.
    private void Fire()
    {
        long generation;
        lock (_gate)
        {
            if (_disposed || _pendingSince is null)
            {
                return;
            }

            generation = _generation;
        }

        lock (_reading)
        {
            var policy = Read();
            lock (_gate)
            {
                if (_disposed || generation != _generation)
                {
                    return;
                }

                _pendingSince = null;
            }

            _report(policy);
        }
    }

    [LibraryImport("advapi32.dll")]
    private static partial int RegNotifyChangeKeyValue(
        SafeRegistryHandle key,
        [MarshalAs(UnmanagedType.Bool)] bool watchSubtree,
        int filter,
        SafeWaitHandle changed,
        [MarshalAs(UnmanagedType.Bool)] bool asynchronous);

    private enum Reach
    {
        Open,
        Denied,
        Missing,
    }

    // The TablePro key and all under it, else the nearest key above it, for its creation or the ACL that lets it in.
    private sealed class Watched : IDisposable
    {
        private const int All = NotifyName | NotifyLastSet | NotifySecurity;
        private const int KeyDeleted = 1018;

        private readonly RegistryKey _root;
        private readonly Action _changed;
        private readonly AutoResetEvent _signal = new(false);
        private readonly RegisteredWaitHandle _wait;
        private readonly Lock _gate = new();
        private RegistryKey? _key;
        private string? _path;
        private bool _subtree;
        private bool _disposed;

        public Watched(RegistryKey root, Action changed)
        {
            _root = root;
            _changed = changed;
            _wait = ThreadPool.RegisterWaitForSingleObject(
                _signal, (_, _) => OnSignal(), null, Timeout.Infinite, executeOnlyOnce: false);
            lock (_gate)
            {
                Arm();
            }
        }

        public void Dispose()
        {
            lock (_gate)
            {
                _disposed = true;
            }

            using var stopped = new ManualResetEvent(false);
            if (_wait.Unregister(stopped))
            {
                stopped.WaitOne();
            }

            lock (_gate)
            {
                _key?.Dispose();
                _key = null;
            }

            _signal.Dispose();
        }

        private void OnSignal()
        {
            lock (_gate)
            {
                if (_disposed)
                {
                    return;
                }

                // Armed again before the values are read, so a change made during the read is not missed.
                Arm();
            }

            _changed();
        }

        // Closing a watched key signals once more, so the key is kept and armed again until the target moves.
        private void Arm()
        {
            var (path, subtree, filter, below) = Target();
            if (_key is null || path != _path || subtree != _subtree)
            {
                _key?.Dispose();
                _key = TryOpen(path);
                _path = _key is null ? null : path;
                _subtree = subtree;
            }

            if (_key is null)
            {
                return;
            }

            var result = RegNotifyChangeKeyValue(
                _key.Handle, subtree, filter | NotifyThreadAgnostic, _signal.SafeWaitHandle, true);
            if (result != 0)
            {
                CrashLog.Note("policy watch", "win32:" + result.ToString(CultureInfo.InvariantCulture));
                _key.Dispose();
                _key = null;
                _path = null;
                // Deleted since it was opened: the next arm watches from above. Any other failure waits for a launch.
                if (result == KeyDeleted)
                {
                    _signal.Set();
                }

                return;
            }

            // A key below that appeared before the watch was armed raised no notification of its own.
            if (below is not null && Reachable(below) != Reach.Missing)
            {
                _signal.Set();
            }
        }

        private (string Path, bool Subtree, int Filter, string? Below) Target() =>
            (Reachable(VendorPath), Reachable(PoliciesPath)) switch
            {
                (Reach.Open, _) => (VendorPath, true, All, null),
                (Reach.Denied, _) => (PoliciesPath, true, All, null),
                (Reach.Missing, Reach.Open) => (PoliciesPath, false, NotifyName, VendorPath),
                (_, Reach.Denied) => (SoftwarePath, true, All, null),
                _ => (SoftwarePath, false, NotifyName, PoliciesPath),
            };

        private Reach Reachable(string path)
        {
            try
            {
                using var key = Open(path);
                return key is null ? Reach.Missing : Reach.Open;
            }
            catch (Exception exception) when (exception is SecurityException or UnauthorizedAccessException)
            {
                return Reach.Denied;
            }
        }

        private RegistryKey? Open(string path) =>
            _root.OpenSubKey(path, RegistryKeyPermissionCheck.ReadSubTree, RegistryRights.Notify);

        private RegistryKey? TryOpen(string path)
        {
            try
            {
                return Open(path);
            }
            catch (Exception exception) when (exception is SecurityException or UnauthorizedAccessException)
            {
                return null;
            }
        }
    }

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

        // A value deleted between listing and reading is gone, not unreadable: the next change reads again.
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
            catch (IOException)
            {
                return null;
            }
        }
    }
}
