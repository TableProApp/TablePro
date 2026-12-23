using Microsoft.UI.Xaml;

namespace TablePro.App.Services;

// Resources/ThemedStyles.xaml, asked by itself since the app does not merge it.
internal static class ThemedStyles
{
    private static readonly ResourceDictionary Styles = new() { Source = new Uri("ms-appx:///Resources/ThemedStyles.xaml") };

    public static Style CriticalText => Named("CriticalTextBlockStyle");

    public static Style CautionText => Named("CautionTextBlockStyle");

    public static Style PlanBarTrack => Named("PlanBarTrackStyle");

    public static Style PlanBarFill => Named("PlanBarFillStyle");

    private static Style Named(string key) => (Style)Styles[key];
}
