using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// The plan's features in the Account section, and the license notices' way into it (docs/decisions/0023).
public sealed partial class SettingsView
{
    private const double FeatureIconSize = 16;

    private void ShowLicenseLinks()
    {
        LicensingGuideLink.NavigateUri = Support.LicensingGuide;
    }

    // Read again at every account change, since a sign-in moves Buy a license from the pricing page to the checkout.
    private void ShowBuyLicense(AccountPanel panel, bool sellsPlans)
    {
        var purchase = _workbench.Purchase(SupportReferrer.Settings);
        BuyLicenseLink.NavigateUri = purchase.Url;
        ShowPurchaseHint(BuyLicenseLink, purchase.Page);
        // Signed out, or signed in on Free, as the macOS app's "You're on Free".
        var offers = panel.Stage == AccountStage.SignedOut || panel.IsFree;
        BuyLicenseLink.Visibility = offers && sellsPlans ? Visibility.Visible : Visibility.Collapsed;
    }

    // The link opens its own page.
    private void OnBuyLicense(object sender, RoutedEventArgs e) =>
        _workbench.UsageData?.UpgradeClicked(SupportReferrer.Settings.Code);

    private static void ShowPurchaseHint(FrameworkElement control, PurchasePage page)
    {
        var hint = LicenseText.PurchaseHint(page);
        ToolTipService.SetToolTip(control, hint);
        AutomationProperties.SetHelpText(control, hint);
    }

    // Each row asks the gate, so Included means what a gated feature would find: a lapsed plan is not included.
    private void ShowPlanFeatures(AccountPanel panel)
    {
        _planFeatures.Clear();
        foreach (var feature in PlanFeatures.OnWindows)
        {
            _planFeatures.Add(FeatureCard(feature.Code, _workbench.Gate(feature.Code) is null));
        }

        PlanFeaturesExpander.Visibility = PlanFeatures.OnWindows.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        // A company server's people get their features from its license, not a plan bought here.
        ShowBuyLicense(panel, _workbench.AccountServerPanel.ShowsPlan);
    }

    private static SettingsCard FeatureCard(string code, bool included)
    {
        var state = new StackPanel { Orientation = Orientation.Horizontal, Spacing = 8 };
        state.Children.Add(new FontIcon { Glyph = included ? "" : "", FontSize = FeatureIconSize });
        state.Children.Add(new TextBlock
        {
            Text = included ? Strings.Get("PlanFeatureIncluded") : Strings.Get("PlanFeatureNotIncluded"),
            VerticalAlignment = VerticalAlignment.Center,
        });
        var card = new SettingsCard
        {
            Header = LicenseText.FeatureName(code),
            Description = LicenseText.FeatureDescription(code),
            Content = state,
        };
        AutomationProperties.SetAutomationId(card, "PlanFeature_" + code);
        return card;
    }

    // From a license notice elsewhere in the app: the Account page is where the account is signed in to and checked.
    public async Task SignInAsync()
    {
        BringIntoView(SettingsPage.Account, AccountCard);
        if (_workbench.AccountPanel.Stage is AccountStage.SignedOut)
        {
            await StartSignInAsync();
        }
    }

    public async Task RefreshAccountAsync()
    {
        BringIntoView(SettingsPage.Account, AccountCard);
        await RunAccountAsync(account => account.RefreshAsync());
    }

    public void ShowAccountSection() => BringIntoView(SettingsPage.Account, AccountCard);
}
