using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Documents;
using Microsoft.UI.Xaml.Media;
using TablePro.Interop;
using Windows.UI;

namespace TablePro.App.Services;

// The production cue: the front connection's colour behind the title bar, the menu bar and the tab strip, and its tags
// named in the title bar, so a window on production reads as production at a glance.
internal static class ConnectionCue
{
    // Light enough that text over the tint keeps its contrast; a dark theme needs more to show at all.
    private const byte LightAlpha = 0x2E;
    private const byte DarkAlpha = 0x47;

    // Null for no colour and in a contrast theme, which keeps its own colours.
    public static SolidColorBrush? Tint(ElementTheme theme, string? color) =>
        EngineIcons.Brush(theme, color) is { Color: var shade }
            ? new SolidColorBrush(Color.FromArgb(theme == ElementTheme.Dark ? DarkAlpha : LightAlpha, shade.R, shade.G, shade.B))
            : null;

    public static void Paint(Control control, Brush? tint)
    {
        ArgumentNullException.ThrowIfNull(control);
        if (tint is null)
        {
            control.ClearValue(Control.BackgroundProperty);
        }
        else
        {
            control.Background = tint;
        }
    }

    public static void Paint(Panel panel, Brush? tint)
    {
        ArgumentNullException.ThrowIfNull(panel);
        if (tint is null)
        {
            panel.ClearValue(Panel.BackgroundProperty);
        }
        else
        {
            panel.Background = tint;
        }
    }

    // A dot in each tag's colour beside its name, one line that trims at its end and reads as one environment label;
    // null for a connection with no tags.
    public static FrameworkElement? Label(IReadOnlyList<ConnectionTag> tags, ElementTheme theme)
    {
        ArgumentNullException.ThrowIfNull(tags);
        if (tags.Count == 0)
        {
            return null;
        }

        var names = Strings.List(tags.Select(tag => tag.Name));
        var label = new TextBlock
        {
            Margin = new Thickness(0, 0, 12, 0),
            VerticalAlignment = VerticalAlignment.Center,
            TextTrimming = TextTrimming.CharacterEllipsis,
            TextWrapping = TextWrapping.NoWrap,
            Style = (Style)Application.Current.Resources["CaptionTextBlockStyle"],
        };
        foreach (var tag in tags)
        {
            var dot = new Run { Text = "●" };
            // Without a colour of its own the dot takes the label's, which follows the window's theme.
            if (EngineIcons.Brush(theme, tag.Color) is { } brush)
            {
                dot.Foreground = brush;
            }
            label.Inlines.Add(dot);
            var last = ReferenceEquals(tag, tags[^1]);
            label.Inlines.Add(new Run { Text = " " + tag.Name + (last ? string.Empty : "   ") });
        }

        ToolTipService.SetToolTip(label, names);
        AutomationProperties.SetName(label, Strings.Format("EnvironmentLabel", names));
        AutomationProperties.SetAutomationId(label, "EnvironmentLabel");
        return label;
    }
}
