using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.ConnectionForm;

// A Grid has no automation peer, so without one the form has no element of its own that UI Automation can find.
internal sealed partial class FormRoot : Grid
{
    protected override AutomationPeer OnCreateAutomationPeer() => new FormRootAutomationPeer(this);

    private sealed partial class FormRootAutomationPeer(FormRoot owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override string GetClassNameCore() => nameof(FormRoot);

        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Pane;
    }
}
