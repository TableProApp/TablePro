using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The intervals a table refreshes at and why it waits, the same under the toolbar's button and in the Database menu.
internal sealed class TableAutoRefreshMenu
{
    private readonly Dictionary<TableAutoRefreshInterval, RadioMenuFlyoutItem> _choices = [];
    private readonly MenuFlyoutSeparator _separator = new();
    private readonly MenuFlyoutItem _note = new() { IsEnabled = false };

    public TableAutoRefreshMenu(IList<MenuFlyoutItemBase> items, Action<TableAutoRefreshInterval> choose)
    {
        // Radio items check each other by group name across the whole app, so each menu has a group of its own.
        var group = "AutoRefresh" + Guid.NewGuid();
        foreach (var interval in TableAutoRefresh.Intervals)
        {
            var item = new RadioMenuFlyoutItem { Text = Title(interval), GroupName = group };
            item.Click += (_, _) => choose(interval);
            _choices.Add(interval, item);
            items.Add(item);
        }

        items.Add(_separator);
        items.Add(_note);
    }

    public void Show(TableAutoRefreshInterval? current, TableAutoRefreshPause? pause)
    {
        foreach (var (interval, item) in _choices)
        {
            item.IsChecked = interval == current;
        }

        var note = Note(pause);
        _note.Text = note ?? string.Empty;
        _note.Visibility = _separator.Visibility = note is null ? Visibility.Collapsed : Visibility.Visible;
    }

    private static string Title(TableAutoRefreshInterval interval) => Strings.Get(interval switch
    {
        TableAutoRefreshInterval.Off => "TableAutoRefreshOff",
        TableAutoRefreshInterval.FiveSeconds => "TableAutoRefreshFiveSeconds",
        TableAutoRefreshInterval.TenSeconds => "TableAutoRefreshTenSeconds",
        TableAutoRefreshInterval.ThirtySeconds => "TableAutoRefreshThirtySeconds",
        TableAutoRefreshInterval.OneMinute => "TableAutoRefreshOneMinute",
        TableAutoRefreshInterval.FiveMinutes => "TableAutoRefreshFiveMinutes",
        _ => throw new ArgumentOutOfRangeException(nameof(interval), interval, null),
    });

    private static string? Note(TableAutoRefreshPause? pause) => pause switch
    {
        TableAutoRefreshPause.Disconnected => Strings.Get("TableAutoRefreshPauseDisconnected"),
        TableAutoRefreshPause.OpenTransaction => Strings.Get("TableAutoRefreshPauseOpenTransaction"),
        TableAutoRefreshPause.UnsavedChanges => Strings.Get("TableAutoRefreshPauseUnsavedChanges"),
        TableAutoRefreshPause.Editing => Strings.Get("TableAutoRefreshPauseEditing"),
        TableAutoRefreshPause.Loading => Strings.Get("TableAutoRefreshPauseLoading"),
        TableAutoRefreshPause.UnkeyedSelection => Strings.Get("TableAutoRefreshPauseUnkeyedSelection"),
        _ => null,
    };
}
