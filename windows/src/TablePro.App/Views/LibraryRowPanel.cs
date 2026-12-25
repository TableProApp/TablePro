using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using Windows.Foundation;

namespace TablePro.App.Views;

// A library row's icon, name, rename box, Local only mark, detail and tags in a line, each as wide as its content until
// the row runs short; then the name, the detail and the tags share what there is. A Grid cannot: its Auto column never
// shrinks, and its star column leaves a gap after a short name.
internal sealed partial class LibraryRowPanel : Panel
{
    private const int NameIndex = 1;
    private const int DetailIndex = 4;
    private const int TagsIndex = 5;
    private const double Spacing = 12;

    protected override Size MeasureOverride(Size availableSize)
    {
        var kept = Spacing * Math.Max(0, Children.Count(IsShown) - 1);
        for (var index = 0; index < Children.Count; index++)
        {
            Children[index].Measure(new Size(double.PositiveInfinity, availableSize.Height));
            if (index is not (NameIndex or DetailIndex or TagsIndex))
            {
                kept += Children[index].DesiredSize.Width;
            }
        }

        UIElement[] shared = [Children[NameIndex], Children[DetailIndex], Children[TagsIndex]];
        var widths = AdaptiveLayout.ShareWidth(
            availableSize.Width - kept, [.. shared.Select(child => child.DesiredSize.Width)]);
        for (var index = 0; index < shared.Length; index++)
        {
            if (widths[index] < shared[index].DesiredSize.Width)
            {
                shared[index].Measure(new Size(widths[index], availableSize.Height));
            }
        }

        return new Size(
            Math.Min(availableSize.Width, kept + shared.Sum(child => child.DesiredSize.Width)),
            Children.Max(child => child.DesiredSize.Height));
    }

    protected override Size ArrangeOverride(Size finalSize)
    {
        var left = 0.0;
        foreach (var child in Children.Where(IsShown))
        {
            var width = child.DesiredSize.Width;
            child.Arrange(new Rect(left, 0, width, finalSize.Height));
            left += width + Spacing;
        }

        return finalSize;
    }

    private static bool IsShown(UIElement child) => child.Visibility == Visibility.Visible;
}
