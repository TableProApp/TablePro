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

    public static Style PlanBarCaution => Named("PlanBarCautionStyle");

    public static Style PlanBarCritical => Named("PlanBarCriticalStyle");

    public static Style PlanDiagramCard => Named("PlanDiagramCardStyle");

    public static Style PlanDiagramSelectedCard => Named("PlanDiagramSelectedCardStyle");

    public static Style PlanDiagramLine => Named("PlanDiagramLineStyle");

    public static Style PlanDiagramArrowHead => Named("PlanDiagramArrowHeadStyle");

    private static Style Named(string key) => (Style)Styles[key];
}
