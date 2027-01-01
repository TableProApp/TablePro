using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Views;

// The reason sits under the field, where the guidance for input errors puts it. A plain string there is cut off at the
// field's edge.
internal static class FieldMessage
{
    public static void Show(Control field, string message) => Set(field, message);

    public static void Clear(Control field) => Set(field, null);

    private static void Set(Control field, string? message)
    {
        var text = message is null
            ? null
            : new TextBlock
            {
                Text = message,
                TextWrapping = TextWrapping.Wrap,
                Style = (Style)Application.Current.Resources["FieldErrorTextStyle"],
            };
        switch (field)
        {
            case TextBox box:
                box.Description = text;
                break;
            case PasswordBox box:
                box.Description = text;
                break;
            case ComboBox box:
                box.Description = text;
                break;
            default:
                break;
        }

        AutomationProperties.SetFullDescription(field, message ?? string.Empty);
    }
}
