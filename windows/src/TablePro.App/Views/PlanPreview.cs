using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;

namespace TablePro.App.Views;

// What a catalog or maintenance question would run: the statements its options plan, or why none can be planned.
internal sealed class PlanPreview
{
    // Collapsed as well as closed, since a closed InfoBar still takes the panel's spacing.
    private readonly InfoBar _error = new()
    {
        Severity = InfoBarSeverity.Error,
        IsClosable = false,
        IsOpen = false,
        Visibility = Visibility.Collapsed,
    };

    private readonly TextBlock _statements = new()
    {
        FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
        TextWrapping = TextWrapping.Wrap,
        IsTextSelectionEnabled = true,
    };

    public PlanPreview(string automationPrefix)
    {
        AutomationProperties.SetAutomationId(_error, automationPrefix + "PlanError");
        AutomationProperties.SetAutomationId(_statements, automationPrefix + "Statements");
        Root.Children.Add(_error);
        Root.Children.Add(_statements);
    }

    public StackPanel Root { get; } = new() { Spacing = 12 };

    public void Show(IReadOnlyList<string> statements)
    {
        CloseError();
        _statements.Text = string.Join("\n\n", statements.Select(statement => statement + ";"));
    }

    public void Clear() => Show([]);

    public void Fail(string message)
    {
        _statements.Text = string.Empty;
        if (_error.IsOpen && _error.Message == message)
        {
            return;
        }

        // Narrator reads an InfoBar when it opens, not when its text changes.
        _error.IsOpen = false;
        _error.Message = message;
        _error.Visibility = Visibility.Visible;
        _error.IsOpen = true;
    }

    private void CloseError()
    {
        _error.IsOpen = false;
        _error.Visibility = Visibility.Collapsed;
    }
}
