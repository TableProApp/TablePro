using CommunityToolkit.WinUI.Controls;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Automation.Provider;
using TablePro.Graphics;

namespace TablePro.App.Views;

// SettingsCard 8.2 offers Invoke without implementing it (CommunityToolkit/Windows#911), so Narrator could not click.
internal sealed partial class ClickableSettingsCard : SettingsCard
{
    public ClickableSettingsCard()
    {
        IsClickEnabled = true;
        Click += (_, args) => Invoked?.Invoke(this, args);
    }

    public event RoutedEventHandler? Invoked;

    protected override AutomationPeer OnCreateAutomationPeer() => new InvokablePeer(this);

    private void InvokeFromAutomation()
    {
        if (!IsEnabled)
        {
            throw new ElementNotEnabledException();
        }

        // Invoke returns at once, as UI Automation asks; the handler may open a window.
        DispatcherQueue.TryEnqueueUi(() => Invoked?.Invoke(this, new RoutedEventArgs()));
    }

    private sealed partial class InvokablePeer(ClickableSettingsCard owner)
        : SettingsCardAutomationPeer(owner), IInvokeProvider
    {
        public void Invoke() => (Owner as ClickableSettingsCard)?.InvokeFromAutomation();
    }
}
