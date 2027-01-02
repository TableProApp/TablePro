using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;

namespace TablePro.App;

// A closed menu gives the keyboard back to what had it before the menu opened.
public sealed partial class MainWindow
{
    private readonly MenuFocus<DependencyObject> _menuFocus = new();

    private void OnMenuBarGettingFocus(UIElement sender, GettingFocusEventArgs args)
    {
        if (args.NewFocusedElement is not MenuBarItem title)
        {
            return;
        }

        var from = args.OldFocusedElement switch
        {
            MenuBarItem => MenuFocusFrom.MenuBar,
            // Nothing has the focus when the chosen item left its menu, as an entry of Open Recent does.
            null or MenuFlyoutItemBase or MenuFlyoutPresenter => MenuFocusFrom.OpenMenu,
            _ => MenuFocusFrom.Window,
        };
        // Left and Right close one menu and open the next.
        var isWalking = args.Direction != FocusNavigationDirection.None
            || Down(Windows.System.VirtualKey.Left) || Down(Windows.System.VirtualKey.Right);
        if (_menuFocus.Enter(title, from, args.OldFocusedElement, isWalking) is FrameworkElement { IsLoaded: true } before)
        {
            _ = args.TrySetNewFocusedElement(before);
        }
    }
}
