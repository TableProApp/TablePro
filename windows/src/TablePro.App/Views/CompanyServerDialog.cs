using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Use a company server (core ADR 0044, App configuration): one address field, the one the administrator hands out.
// Continue has the core check the address and run its discovery; the dialog stays open on a refusal and says why, and
// once it closes chosen, Settings starts the sign-in there.
internal static class CompanyServerDialog
{
    // True once the core took the server.
    public static async Task<bool> ShowAsync(FrameworkElement owner, Workbench workbench)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(workbench);
        var address = new TextBox
        {
            Header = Strings.Get("CompanyServerAddressHeader"),
            PlaceholderText = Strings.Get("CompanyServerAddressPlaceholder"),
            IsSpellCheckEnabled = false,
            InputScope = new InputScope { Names = { new InputScopeName(InputScopeNameValue.Url) } },
        };
        AutomationProperties.SetAutomationId(address, "CompanyServerAddress");
        var notice = new InfoBar
        {
            Severity = InfoBarSeverity.Error,
            IsClosable = false,
            Visibility = Visibility.Collapsed,
        };
        AutomationProperties.SetAutomationId(notice, "CompanyServerNotice");
        var working = KeyDialogs.Working(Strings.Get("CompanyServerChecking"));
        working.Visibility = Visibility.Collapsed;
        var content = new StackPanel { Spacing = 12, MaxWidth = 480 };
        content.Children.Add(KeyDialogs.Paragraph(Strings.Get("CompanyServerMessage")));
        content.Children.Add(address);
        content.Children.Add(working);
        content.Children.Add(notice);
        var dialog = KeyDialogs.Dialog(owner, "CompanyServerDialog");
        dialog.Title = Strings.Get("CompanyServerTitle");
        dialog.Content = content;
        dialog.PrimaryButtonText = Strings.Get("CompanyServerContinue");
        dialog.CloseButtonText = Strings.Get("Cancel");
        dialog.IsPrimaryButtonEnabled = false;
        address.TextChanged += (_, _) =>
            dialog.IsPrimaryButtonEnabled = CompanyServerAddress.Parse(address.Text) is not null;

        var chosen = false;
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            if (CompanyServerAddress.Parse(address.Text) is not { } origin)
            {
                args.Cancel = true;
                return;
            }

            var deferral = args.GetDeferral();
            address.IsEnabled = false;
            dialog.IsPrimaryButtonEnabled = false;
            notice.IsOpen = false;
            notice.Visibility = Visibility.Collapsed;
            working.Visibility = Visibility.Visible;
            try
            {
                await workbench.ChooseServerAsync(origin).ConfigureAwait(true);
                chosen = true;
            }
            catch (TableProException exception)
            {
                CrashLog.Note("company server", exception.Code);
                notice.Message = Strings.Error(exception.Error);
                notice.Visibility = Visibility.Visible;
                notice.IsOpen = true;
                args.Cancel = true;
            }
            finally
            {
                working.Visibility = Visibility.Collapsed;
                address.IsEnabled = true;
                dialog.IsPrimaryButtonEnabled = CompanyServerAddress.Parse(address.Text) is not null;
                deferral.Complete();
            }
        };
        await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        return chosen;
    }
}
