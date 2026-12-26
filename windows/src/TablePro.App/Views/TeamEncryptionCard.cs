using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;

namespace TablePro.App.Views;

// A team's encryption row on the Team keys page. It changes in place, since a conversion reports each batch and a new
// row would take the keyboard focus off its buttons.
internal sealed class TeamEncryptionCard
{
    private const string LockGlyph = "\uE72E";
    private const string OpenLockGlyph = "\uE785";
    private const string WarningGlyph = "\uE7BA";

    private readonly TeamEncryptionModel _model;
    private readonly Func<TeamEncryptionAction, Task> _run;
    private readonly string _team;
    private readonly FontIcon _icon = new();
    private readonly ProgressBar _bar = new() { Width = 120, VerticalAlignment = VerticalAlignment.Center };
    private readonly TextBlock _count = new() { VerticalAlignment = VerticalAlignment.Center };
    private readonly StackPanel _buttons = new() { Orientation = Orientation.Horizontal, Spacing = 8 };
    private IReadOnlyList<TeamEncryptionAction> _actions = [];

    public TeamEncryptionCard(TeamEncryptionModel model, Func<TeamEncryptionAction, Task> run)
    {
        _model = model;
        _run = run;
        _team = TeamText.Team(model.View.Name);
        var content = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 12 };
        content.Children.Add(_bar);
        content.Children.Add(_count);
        content.Children.Add(_buttons);
        Element = new SettingsCard { Header = Strings.Get("TeamEncryptionHeader"), HeaderIcon = _icon, Content = content };
        AutomationProperties.SetAutomationId(Element, "TeamEncryptionCard");
        AutomationProperties.SetAutomationId(_bar, "TeamEncryptionProgress");
        AutomationProperties.SetName(_bar, Strings.Format("TeamEncryptionProgressName", _team));
        Show();
    }

    public SettingsCard Element { get; }

    public void Show()
    {
        if (_model.Row is not { } row)
        {
            return;
        }

        Element.Description = row.Line == TeamEncryptionLine.ReadingProgress && _model.LoadFailure is { } failure
            ? Strings.Error(failure)
            : TeamEncryptionText.Describe(row);
        _icon.Glyph = row.Warns ? WarningGlyph : row.Line == TeamEncryptionLine.Encrypted ? LockGlyph : OpenLockGlyph;
        var progress = row.Progress;
        _bar.Visibility = _count.Visibility = progress is null ? Visibility.Collapsed : Visibility.Visible;
        if (progress is { } shown)
        {
            _bar.Maximum = shown.Total;
            _bar.Value = shown.Done;
            _bar.ShowPaused = row.Line != TeamEncryptionLine.Converting;
            _count.Text = TeamEncryptionText.Progress(shown);
        }

        ShowButtons(row.Actions);
    }

    private void ShowButtons(IReadOnlyList<TeamEncryptionAction> actions)
    {
        var enabled = _model.Work is null;
        if (_actions.SequenceEqual(actions))
        {
            foreach (var button in _buttons.Children.OfType<Button>())
            {
                button.IsEnabled = enabled;
            }

            return;
        }

        var held = HoldsFocus();
        _actions = actions;
        _buttons.Children.Clear();
        foreach (var action in actions)
        {
            var text = TeamEncryptionText.Action(action);
            var button = new Button { Content = text, IsEnabled = enabled };
            AutomationProperties.SetAutomationId(button, "TeamEncryption" + action);
            AutomationProperties.SetName(button, Strings.Format("TeamEncryptionActionName", text, _team));
            button.Click += async (_, _) => await _run(action).ConfigureAwait(true);
            _buttons.Children.Add(button);
        }

        // Pause turns into Resume under the keyboard.
        if (held)
        {
            _buttons.Children.OfType<Button>().FirstOrDefault()?.Focus(FocusState.Programmatic);
        }
    }

    private bool HoldsFocus()
    {
        if (_buttons.XamlRoot is not { } root)
        {
            return false;
        }

        for (var element = FocusManager.GetFocusedElement(root) as DependencyObject;
             element is not null;
             element = VisualTreeHelper.GetParent(element))
        {
            if (ReferenceEquals(element, _buttons))
            {
                return true;
            }
        }

        return false;
    }
}
