using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Views;

namespace TablePro.App;

// F6 and Shift+F6 between the parts of the window, which WinUI leaves to the app.
public sealed partial class MainWindow
{
    // The next pane that takes the keyboard, around both ends; one with nothing to focus is passed over.
    private void StepPane(int step)
    {
        var panes = Panes();
        var at = FocusedPane(panes);
        for (var tried = 0; tried < panes.Count; tried++)
        {
            at = TabStrip.Step(at, panes.Count, step);
            if (Enter(panes, at))
            {
                return;
            }
        }
    }

    // As the window shows them from the leading edge.
    private List<WindowPane> Panes()
    {
        var panes = new List<WindowPane>();
        if (Rail.IsPaneVisible)
        {
            panes.Add(new WindowPane(Rail, () => (Rail.SelectedItem as Control)?.Focus(FocusState.Keyboard)));
        }

        if (Workspace is { } workspace)
        {
            panes.AddRange(workspace.Panes());
        }
        else if (Rail.Content is SettingsView settings)
        {
            panes.AddRange(settings.Panes());
        }
        else if (Rail.Content is DependencyObject page)
        {
            panes.Add(new WindowPane(page));
        }

        return panes;
    }

    private bool Enter(List<WindowPane> panes, int at)
    {
        panes[at].Focus?.Invoke();
        if (FocusedPane(panes) != at
            && FocusManager.FindFirstFocusableElement(panes[at].Root) is UIElement first)
        {
            _ = first.Focus(FocusState.Keyboard);
        }

        return FocusedPane(panes) == at;
    }

    // The innermost, since the rail holds the page and a tab holds its results. -1 with the focus in none.
    private int FocusedPane(List<WindowPane> panes)
    {
        for (var element = FocusManager.GetFocusedElement(Root.XamlRoot) as DependencyObject;
            element is not null;
            element = VisualTreeHelper.GetParent(element))
        {
            var at = panes.FindIndex(pane => ReferenceEquals(pane.Root, element));
            if (at >= 0)
            {
                return at;
            }
        }

        return -1;
    }
}
