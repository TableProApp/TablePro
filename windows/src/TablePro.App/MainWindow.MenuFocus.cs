using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;

namespace TablePro.App;

// A closed menu gives the keyboard back to what had it before the menu opened.
public sealed partial class MainWindow
{
    private MenuFocus<DependencyObject>? _menuFocus;

    private void OnMenuBarGettingFocus(UIElement sender, GettingFocusEventArgs args)
    {
        if (args.NewFocusedElement is not MenuBarItem title)
        {
            return;
        }

        var from = args.OldFocusedElement switch
        {
            MenuBarItem => MenuFocusFrom.MenuBar,
            // A closing menu hands the focus to its popup first. Nothing has it when the chosen item left the menu, as
            // an entry of Open Recent does.
            null or Popup or MenuFlyoutItemBase or MenuFlyoutPresenter => MenuFocusFrom.OpenMenu,
            _ => MenuFocusFrom.Window,
        };
        // Left and Right close one menu and open the next.
        var isWalking = args.Direction != FocusNavigationDirection.None
            || Down(Windows.System.VirtualKey.Left) || Down(Windows.System.VirtualKey.Right);
        _menuFocus ??= new(CanTakeKeyboard);
        if (_menuFocus.Enter(title, from, args.OldFocusedElement, isWalking) is { } before)
        {
            _ = args.TrySetNewFocusedElement(before);
        }
    }

    // A menu's command took away what had the keyboard before. Its shortcut runs it too, with no menu open.
    private bool MenuPlaceIsGone => FocusManager.GetFocusedElement(Root.XamlRoot) is MenuFlyoutItemBase
        && _menuFocus?.Place is { } place && !CanTakeKeyboard(place);

    private bool CanTakeKeyboard(DependencyObject place)
    {
        if (place is not Control { IsLoaded: true } control
            || !(control.IsEnabled || control.AllowFocusWhenDisabled)
            || control.XamlRoot != AppMenuBar.XamlRoot)
        {
            return false;
        }

        var inside = new HashSet<DependencyObject>();
        for (DependencyObject? at = control; at is not null; at = VisualTreeHelper.GetParent(at))
        {
            // A pane is still there while it closes.
            if (at is SplitView { IsPaneOpen: false, Pane: { } pane } split
                && split.DisplayMode is SplitViewDisplayMode.Inline or SplitViewDisplayMode.Overlay
                && inside.Contains(pane))
            {
                return false;
            }

            if (at is UIElement { Visibility: not Visibility.Visible })
            {
                return false;
            }

            if (ReferenceEquals(at, Root))
            {
                return true;
            }

            inside.Add(at);
        }

        // Out of the window, as a closed tab is.
        return false;
    }
}
