namespace TablePro.Interop;

public enum TableAutoRefreshInterval
{
    Off,
    FiveSeconds,
    TenSeconds,
    ThirtySeconds,
    OneMinute,
    FiveMinutes,
}

public enum TableAutoRefreshPause
{
    NotVisible,
    Disconnected,
    OtherViewMode,
    OpenTransaction,
    UnsavedChanges,
    Editing,
    Interacting,
    ValueWindowOpen,
    Loading,
    SafeModePrompt,
    UnkeyedSelection,
}

public abstract record TableAutoRefreshDecision
{
    private TableAutoRefreshDecision()
    {
    }

    public sealed record Refresh : TableAutoRefreshDecision
    {
        public static Refresh Instance { get; } = new();
    }

    public sealed record Wait(TableAutoRefreshPause Pause) : TableAutoRefreshDecision;

    public sealed record Stopped : TableAutoRefreshDecision
    {
        public static Stopped Instance { get; } = new();
    }
}

public readonly record struct TableAutoRefreshGate
{
    public TableAutoRefreshGate()
    {
    }

    public bool IsTableTab { get; init; } = true;

    public bool PreviousTickFailed { get; init; }

    public bool HasLoaded { get; init; } = true;

    public bool WindowIsVisible { get; init; } = true;

    public bool IsSelectedInWindow { get; init; } = true;

    public bool IsConnected { get; init; } = true;

    public bool IsDataView { get; init; } = true;

    public bool HoldsTransaction { get; init; }

    public bool HoldsUnsavedWork { get; init; }

    public bool HasSidebarDataWork { get; init; }

    public bool IsEditingCell { get; init; }

    public bool GridHoldsTransientUi { get; init; }

    public bool GridIsTrackingInteraction { get; init; }

    public bool InspectorHoldsValueWindow { get; init; }

    public bool IsLoading { get; init; }

    public bool IsCountPending { get; init; }

    public bool IsLoadingMore { get; init; }

    public bool ShowsSafeModePrompt { get; init; }

    public bool HasSelection { get; init; }

    public bool HasPrimaryKey { get; init; } = true;
}

// Thin pass-through to the shared Rust core's auto-refresh presets, pause note rules, and gate evaluation.
public static class TableAutoRefresh
{
    public static IReadOnlyList<TableAutoRefreshInterval> Intervals =>
        [.. Native.CoreMethods.TableAutoRefreshIntervals().Select(FromNative)];

    public static ulong Seconds(TableAutoRefreshInterval interval) =>
        Native.CoreMethods.TableAutoRefreshIntervalSeconds(ToNative(interval));

    public static bool IsOn(TableAutoRefreshInterval interval) =>
        Native.CoreMethods.TableAutoRefreshIntervalIsOn(ToNative(interval));

    public static TableAutoRefreshInterval? FromSeconds(ulong seconds) =>
        Native.CoreMethods.TableAutoRefreshIntervalFromSeconds(seconds) is { } native ? FromNative(native) : null;

    public static bool HasNote(TableAutoRefreshPause pause) =>
        Native.CoreMethods.TableAutoRefreshPauseHasNote(ToNative(pause));

    public static TableAutoRefreshDecision Evaluate(TableAutoRefreshGate gate)
    {
        var decision = Native.CoreMethods.EvaluateTableAutoRefresh(new Native.TableAutoRefreshGateArg(
            IsTableTab: gate.IsTableTab,
            PreviousTickFailed: gate.PreviousTickFailed,
            HasLoaded: gate.HasLoaded,
            WindowIsVisible: gate.WindowIsVisible,
            IsSelectedInWindow: gate.IsSelectedInWindow,
            IsConnected: gate.IsConnected,
            IsDataView: gate.IsDataView,
            HoldsTransaction: gate.HoldsTransaction,
            HoldsUnsavedWork: gate.HoldsUnsavedWork,
            HasSidebarDataWork: gate.HasSidebarDataWork,
            IsEditingCell: gate.IsEditingCell,
            GridHoldsTransientUi: gate.GridHoldsTransientUi,
            GridIsTrackingInteraction: gate.GridIsTrackingInteraction,
            InspectorHoldsValueWindow: gate.InspectorHoldsValueWindow,
            IsLoading: gate.IsLoading,
            IsCountPending: gate.IsCountPending,
            IsLoadingMore: gate.IsLoadingMore,
            ShowsSafeModePrompt: gate.ShowsSafeModePrompt,
            HasSelection: gate.HasSelection,
            HasPrimaryKey: gate.HasPrimaryKey));
        return decision switch
        {
            Native.TableAutoRefreshDecisionInfo.Refresh => TableAutoRefreshDecision.Refresh.Instance,
            Native.TableAutoRefreshDecisionInfo.Wait wait => new TableAutoRefreshDecision.Wait(FromNative(wait.Pause)),
            _ => TableAutoRefreshDecision.Stopped.Instance,
        };
    }

    private static Native.TableAutoRefreshIntervalTag ToNative(TableAutoRefreshInterval interval) => interval switch
    {
        TableAutoRefreshInterval.Off => Native.TableAutoRefreshIntervalTag.Off,
        TableAutoRefreshInterval.FiveSeconds => Native.TableAutoRefreshIntervalTag.FiveSeconds,
        TableAutoRefreshInterval.TenSeconds => Native.TableAutoRefreshIntervalTag.TenSeconds,
        TableAutoRefreshInterval.ThirtySeconds => Native.TableAutoRefreshIntervalTag.ThirtySeconds,
        TableAutoRefreshInterval.OneMinute => Native.TableAutoRefreshIntervalTag.OneMinute,
        TableAutoRefreshInterval.FiveMinutes => Native.TableAutoRefreshIntervalTag.FiveMinutes,
        _ => throw new ArgumentOutOfRangeException(nameof(interval), interval, null),
    };

    private static TableAutoRefreshInterval FromNative(Native.TableAutoRefreshIntervalTag tag) => tag switch
    {
        Native.TableAutoRefreshIntervalTag.Off => TableAutoRefreshInterval.Off,
        Native.TableAutoRefreshIntervalTag.FiveSeconds => TableAutoRefreshInterval.FiveSeconds,
        Native.TableAutoRefreshIntervalTag.TenSeconds => TableAutoRefreshInterval.TenSeconds,
        Native.TableAutoRefreshIntervalTag.ThirtySeconds => TableAutoRefreshInterval.ThirtySeconds,
        Native.TableAutoRefreshIntervalTag.OneMinute => TableAutoRefreshInterval.OneMinute,
        Native.TableAutoRefreshIntervalTag.FiveMinutes => TableAutoRefreshInterval.FiveMinutes,
        _ => throw new ArgumentOutOfRangeException(nameof(tag), tag, null),
    };

    private static Native.TableAutoRefreshPauseTag ToNative(TableAutoRefreshPause pause) => pause switch
    {
        TableAutoRefreshPause.NotVisible => Native.TableAutoRefreshPauseTag.NotVisible,
        TableAutoRefreshPause.Disconnected => Native.TableAutoRefreshPauseTag.Disconnected,
        TableAutoRefreshPause.OtherViewMode => Native.TableAutoRefreshPauseTag.OtherViewMode,
        TableAutoRefreshPause.OpenTransaction => Native.TableAutoRefreshPauseTag.OpenTransaction,
        TableAutoRefreshPause.UnsavedChanges => Native.TableAutoRefreshPauseTag.UnsavedChanges,
        TableAutoRefreshPause.Editing => Native.TableAutoRefreshPauseTag.Editing,
        TableAutoRefreshPause.Interacting => Native.TableAutoRefreshPauseTag.Interacting,
        TableAutoRefreshPause.ValueWindowOpen => Native.TableAutoRefreshPauseTag.ValueWindowOpen,
        TableAutoRefreshPause.Loading => Native.TableAutoRefreshPauseTag.Loading,
        TableAutoRefreshPause.SafeModePrompt => Native.TableAutoRefreshPauseTag.SafeModePrompt,
        TableAutoRefreshPause.UnkeyedSelection => Native.TableAutoRefreshPauseTag.UnkeyedSelection,
        _ => throw new ArgumentOutOfRangeException(nameof(pause), pause, null),
    };

    private static TableAutoRefreshPause FromNative(Native.TableAutoRefreshPauseTag tag) => tag switch
    {
        Native.TableAutoRefreshPauseTag.NotVisible => TableAutoRefreshPause.NotVisible,
        Native.TableAutoRefreshPauseTag.Disconnected => TableAutoRefreshPause.Disconnected,
        Native.TableAutoRefreshPauseTag.OtherViewMode => TableAutoRefreshPause.OtherViewMode,
        Native.TableAutoRefreshPauseTag.OpenTransaction => TableAutoRefreshPause.OpenTransaction,
        Native.TableAutoRefreshPauseTag.UnsavedChanges => TableAutoRefreshPause.UnsavedChanges,
        Native.TableAutoRefreshPauseTag.Editing => TableAutoRefreshPause.Editing,
        Native.TableAutoRefreshPauseTag.Interacting => TableAutoRefreshPause.Interacting,
        Native.TableAutoRefreshPauseTag.ValueWindowOpen => TableAutoRefreshPause.ValueWindowOpen,
        Native.TableAutoRefreshPauseTag.Loading => TableAutoRefreshPause.Loading,
        Native.TableAutoRefreshPauseTag.SafeModePrompt => TableAutoRefreshPause.SafeModePrompt,
        Native.TableAutoRefreshPauseTag.UnkeyedSelection => TableAutoRefreshPause.UnkeyedSelection,
        _ => throw new ArgumentOutOfRangeException(nameof(tag), tag, null),
    };
}
