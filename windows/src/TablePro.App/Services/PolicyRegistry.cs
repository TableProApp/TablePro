using System.Globalization;
using System.Runtime.InteropServices;
using System.Security;
using System.Security.AccessControl;
using Microsoft.Win32;
using Microsoft.Win32.SafeHandles;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// The policy Group Policy or an MDM's ADMX writes under SOFTWARE\Policies\TablePro\TablePro, in HKLM and HKCU
// (docs/decisions/0035-managed-policy.md). An MDM raises no Group Policy event, so each Policies key is watched with
// RegNotifyChangeKeyValue.
internal sealed partial class PolicyRegistry : IDisposable
{
    private const string PoliciesPath = @"SOFTWARE\Policies";
    private const int NotifyName = 0x1;
    private const int NotifyLastSet = 0x4;
    // Lets a pool thread arm the watch: without it the watch ends with the thread that asked for it.
    private const int NotifyThreadAgnostic = 0x10000000;

    // Group Policy deletes a key's values before it writes them again, so a read waits for the writes to settle: half a
    // list read mid-refresh could force a provider for a moment and turn sync off.
    private static readonly TimeSpan Settle = TimeSpan.FromSeconds(2);

    private readonly List<Watched> _watched = [];
    private readonly Timer _settle;

    private PolicyRegistry(Action changed)
    {
        _settle = new Timer(_ => changed(), null, Timeout.InfiniteTimeSpan, Timeout.InfiniteTimeSpan);
    }

    public static ManagedPolicy Read() =>
        ManagedPolicyReader.Read(
            [Hive.Open(Registry.LocalMachine), Hive.Open(Registry.CurrentUser)],
            (key, why) => CrashLog.Note("policy " + key, why));

    // `changed` runs on a pool thread once the values under either Policies key stopped changing.
    public static PolicyRegistry Watch(Action changed)
    {
        ArgumentNullException.ThrowIfNull(changed);
        var watch = new PolicyRegistry(changed);
        foreach (var root in new[] { Registry.LocalMachine, Registry.CurrentUser })
        {
            if (Watched.Start(root, watch.Changed) is { } watched)
            {
                watch._watched.Add(watched);
            }
        }

        return watch;
    }

    public void Dispose()
    {
        foreach (var watched in _watched)
        {
            watched.Dispose();
        }

        _watched.Clear();
        _settle.Dispose();
    }

    private void Changed() => _settle.Change(Settle, Timeout.InfiniteTimeSpan);

    [LibraryImport("advapi32.dll")]
    private static partial int RegNotifyChangeKeyValue(
        SafeRegistryHandle key,
        [MarshalAs(UnmanagedType.Bool)] bool watchSubtree,
        int filter,
        SafeWaitHandle changed,
        [MarshalAs(UnmanagedType.Bool)] bool asynchronous);

    private sealed class Watched : IDisposable
    {
        private readonly RegistryKey _key;
        private readonly AutoResetEvent _changed = new(false);
        private readonly Action _report;
        private readonly RegisteredWaitHandle _wait;

        private Watched(RegistryKey key, Action report)
        {
            _key = key;
            _report = report;
            _wait = ThreadPool.RegisterWaitForSingleObject(
                _changed, (_, _) => OnChanged(), null, Timeout.Infinite, executeOnlyOnce: false);
        }

        // Null when the key is missing or the watch could not start; the values are then read at the next launch.
        public static Watched? Start(RegistryKey root, Action report)
        {
            RegistryKey? key;
            try
            {
                key = root.OpenSubKey(PoliciesPath, RegistryKeyPermissionCheck.ReadSubTree, RegistryRights.Notify);
            }
            catch (Exception exception) when (exception is SecurityException or UnauthorizedAccessException)
            {
                CrashLog.Note("policy watch", exception.GetType().Name);
                return null;
            }

            if (key is null)
            {
                return null;
            }

            var watched = new Watched(key, report);
            if (!watched.Arm())
            {
                watched.Dispose();
                return null;
            }

            return watched;
        }

        public void Dispose()
        {
            _wait.Unregister(null);
            _key.Dispose();
            _changed.Dispose();
        }

        // Armed again before the values are read, so a change made during the read is not missed.
        private void OnChanged()
        {
            Arm();
            _report();
        }

        private bool Arm()
        {
            var result = RegNotifyChangeKeyValue(
                _key.Handle,
                true,
                NotifyName | NotifyLastSet | NotifyThreadAgnostic,
                _changed.SafeWaitHandle,
                true);
            if (result != 0)
            {
                CrashLog.Note("policy watch", "win32:" + result.ToString(CultureInfo.InvariantCulture));
            }

            return result == 0;
        }
    }

    // What one hive holds, read whole at once so a read never mixes values from before and after a change.
    private sealed class Hive : IPolicyHive
    {
        private readonly Dictionary<string, PolicyValue> _values = new(StringComparer.OrdinalIgnoreCase);
        private readonly Dictionary<string, List<PolicyValue>> _lists = new(StringComparer.OrdinalIgnoreCase);

        public bool Unreadable { get; private init; }

        public static Hive Open(RegistryKey root)
        {
            try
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
            catch (Exception exception) when (exception is SecurityException or UnauthorizedAccessException)
            {
                return new Hive { Unreadable = true };
            }
        }

        public PolicyValue? Value(string name) => _values.GetValueOrDefault(name);

        public IReadOnlyList<PolicyValue>? List(string name) => _lists.GetValueOrDefault(name);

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
