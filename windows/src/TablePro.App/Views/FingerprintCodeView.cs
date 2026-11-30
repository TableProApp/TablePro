using Microsoft.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Automation.Peers;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using Windows.Foundation;

namespace TablePro.App.Views;

// Black on white in either theme, as on the Mac, so a camera reads it (docs/decisions/0045).
internal sealed partial class FingerprintCodeView : Grid
{
    public FingerprintCodeView(FingerprintCodeLayout layout)
    {
        ArgumentNullException.ThrowIfNull(layout);
        Width = layout.Side;
        Height = layout.Side;
        Background = new SolidColorBrush(Colors.White);
        CornerRadius = (CornerRadius)Application.Current.Resources["OverlayCornerRadius"];
        // One geometry for every run, so neighbouring modules leave no anti-aliased seam between them.
        var modules = new PathGeometry();
        foreach (var run in layout.Runs)
        {
            var left = run.Column * layout.ModuleSide;
            var top = run.Row * layout.ModuleSide;
            var right = (run.Column + run.Length) * layout.ModuleSide;
            var bottom = (run.Row + 1) * layout.ModuleSide;
            var figure = new PathFigure { StartPoint = new Point(left, top), IsClosed = true, IsFilled = true };
            figure.Segments.Add(new LineSegment { Point = new Point(right, top) });
            figure.Segments.Add(new LineSegment { Point = new Point(right, bottom) });
            figure.Segments.Add(new LineSegment { Point = new Point(left, bottom) });
            modules.Figures.Add(figure);
        }

        Children.Add(new Microsoft.UI.Xaml.Shapes.Path
        {
            Data = modules,
            Fill = new SolidColorBrush(Colors.Black),
            Margin = new Thickness(layout.Margin),
            HorizontalAlignment = HorizontalAlignment.Left,
            VerticalAlignment = VerticalAlignment.Top,
        });
        AutomationProperties.SetName(this, Strings.Get("TeamOwnWordsCodeName"));
        AutomationProperties.SetAutomationId(this, "TeamOwnWordsCode");
    }

    // A Grid has no peer of its own; the code reads as a picture with its name, as the Mac's image does.
    protected override AutomationPeer OnCreateAutomationPeer() => new CodeAutomationPeer(this);

    private sealed partial class CodeAutomationPeer(FingerprintCodeView owner) : FrameworkElementAutomationPeer(owner)
    {
        protected override string GetClassNameCore() => nameof(FingerprintCodeView);

        protected override AutomationControlType GetAutomationControlTypeCore() => AutomationControlType.Image;
    }
}
