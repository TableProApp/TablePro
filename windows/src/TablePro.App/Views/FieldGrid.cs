using Microsoft.UI.Xaml.Controls;
using Windows.Foundation;

namespace TablePro.App.Views;

// Fills the width it is offered; offered no limit, as beside a setting's header, it asks for Beside.
internal sealed partial class FieldGrid : Grid
{
    public double Beside { get; set; } = 240;

    protected override Size MeasureOverride(Size availableSize)
    {
        var width = double.IsInfinity(availableSize.Width) ? Beside : availableSize.Width;
        var measured = base.MeasureOverride(new Size(width, availableSize.Height));
        return new Size(width, measured.Height);
    }
}
