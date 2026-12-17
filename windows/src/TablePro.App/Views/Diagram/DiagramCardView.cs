using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;

namespace TablePro.App.Views;

// One table of the diagram as the keyboard and a screen reader meet it: it takes the focus and carries the table's name
// and description, and draws the card where the core placed it.
internal sealed partial class DiagramCardView : ContentControl
{
    public DiagramCardView(int index)
    {
        Index = index;
        IsTabStop = true;
        UseSystemFocusVisuals = true;
        FocusVisualMargin = new Thickness(-3);
        HorizontalContentAlignment = HorizontalAlignment.Stretch;
        VerticalContentAlignment = VerticalAlignment.Stretch;
        Padding = new Thickness(0);
    }

    public int Index { get; }

    public bool IsSelected { get; set; }

    protected override AutomationPeer OnCreateAutomationPeer() => new CardAutomationPeer(this);

    private sealed partial class CardAutomationPeer(DiagramCardView owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override string GetClassNameCore() => nameof(DiagramCardView);

        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.ListItem;

        protected override bool IsKeyboardFocusableCore() => true;
    }
}

// The diagram's cards and lines, which a screen reader reads as a list of the schema's tables.
internal sealed partial class DiagramSurface : Canvas
{
    protected override AutomationPeer OnCreateAutomationPeer() => new SurfaceAutomationPeer(this);

    private sealed partial class SurfaceAutomationPeer(DiagramSurface owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override string GetClassNameCore() => nameof(DiagramSurface);

        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.List;
    }
}
