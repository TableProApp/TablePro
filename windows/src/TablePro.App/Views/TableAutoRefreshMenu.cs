using Microsoft.UI.Xaml.Controls;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Populates the table toolbar button flyout and Database > Auto Refresh submenu with identical items and pause note.
internal static class TableAutoRefreshMenu
{
    public static string Title(TableAutoRefreshInterval interval) => Strings.Get(interval switch
    {
        TableAutoRefreshInterval.Off => "TableAutoRefreshOff",
        TableAutoRefreshInterval.FiveSeconds => "TableAutoRefreshFiveSeconds",
        TableAutoRefreshInterval.TenSeconds => "TableAutoRefreshTenSeconds",
        TableAutoRefreshInterval.ThirtySeconds => "TableAutoRefreshThirtySeconds",
        TableAutoRefreshInterval.OneMinute => "TableAutoRefreshOneMinute",
        TableAutoRefreshInterval.FiveMinutes => "TableAutoRefreshFiveMinutes",
        _ => throw new ArgumentOutOfRangeException(nameof(interval), interval, null),
    });

    public static string? PauseNote(TableAutoRefreshPause? pause) => pause switch
    {
        TableAutoRefreshPause.Disconnected => Strings.Get("TableAutoRefreshPauseDisconnected"),
        TableAutoRefreshPause.OpenTransaction => Strings.Get("TableAutoRefreshPauseOpenTransaction"),
        TableAutoRefreshPause.UnsavedChanges => Strings.Get("TableAutoRefreshPauseUnsavedChanges"),
        TableAutoRefreshPause.Editing => Strings.Get("TableAutoRefreshPauseEditing"),
        TableAutoRefreshPause.ValueWindowOpen => Strings.Get("TableAutoRefreshPauseValueWindowOpen"),
        TableAutoRefreshPause.Loading => Strings.Get("TableAutoRefreshPauseLoading"),
        TableAutoRefreshPause.UnkeyedSelection => Strings.Get("TableAutoRefreshPauseUnkeyedSelection"),
        _ => null,
    };

    public static void Populate(
        IList<MenuFlyoutItemBase> items,
        string groupName,
        TableAutoRefreshInterval? current,
        TableAutoRefreshPause? pause,
        Action<TableAutoRefreshInterval> select)
    {
        items.Clear();
        foreach (var interval in TableAutoRefresh.Intervals)
        {
            var chosen = interval;
            var item = new RadioMenuFlyoutItem
            {
                Text = Title(interval),
                GroupName = groupName,
                IsChecked = interval == current,
            };
            item.Click += (_, _) => select(chosen);
            items.Add(item);
        }

        if (current is { } active && TableAutoRefresh.IsOn(active) && PauseNote(pause) is { } note)
        {
            items.Add(new MenuFlyoutSeparator());
            items.Add(new MenuFlyoutItem { Text = note, IsEnabled = false });
        }
    }
}
