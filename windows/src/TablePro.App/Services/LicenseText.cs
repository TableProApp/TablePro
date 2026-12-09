using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Services;

// A license notice in words; an account state reads here as Settings words it, so it reads the same everywhere.
internal static class LicenseText
{
    public static string FeatureName(string code) => Strings.Get("PlanFeature_" + code);

    public static string FeatureDescription(string code) => Strings.Get("PlanFeatureDescription_" + code);

    public static string Title(LicenseNotice notice, string feature)
    {
        ArgumentNullException.ThrowIfNull(notice);
        return notice.Kind switch
        {
            LicenseNoticeKind.NeedsPlan => NeedsPlanTitle(notice, FeatureName(feature)),
            LicenseNoticeKind.DeviceLimit => Strings.Get("DeviceLimitTitle"),
            LicenseNoticeKind.Expired => Strings.Get("AccountExpiredTitle"),
            LicenseNoticeKind.OfflineFileExpired => Strings.Get("LicenseOfflineExpiredTitle"),
            _ => Strings.Get("AccountRefreshFailedTitle"),
        };
    }

    public static string Message(LicenseNotice notice, string feature)
    {
        ArgumentNullException.ThrowIfNull(notice);
        return notice switch
        {
            { Kind: LicenseNoticeKind.NeedsPlan } => FeatureDescription(feature),
            { Kind: LicenseNoticeKind.DeviceLimit } => Strings.Get("LicenseDeviceLimitMessage"),
            { Kind: LicenseNoticeKind.Expired } => Strings.Get("AccountExpiredMessage"),
            { Kind: LicenseNoticeKind.OfflineFileExpired } => Strings.Get("LicenseOfflineExpiredMessage"),
            { Code: { } code } => Strings.Error(new CoreError(code, [code], code, null, null)),
            _ => Strings.Get("LicenseNotVerifiedMessage"),
        };
    }

    // The notice's own action or its alternative. The title names the plan, so Buy a license never does.
    public static string Action(LicenseNotice notice, LicenseAction action)
    {
        ArgumentNullException.ThrowIfNull(notice);
        return action switch
        {
            LicenseAction.SignIn => Strings.Get("AccountSignIn"),
            LicenseAction.Purchase => Strings.Get("LicenseBuy"),
            LicenseAction.TryAgain => Strings.Get("AccountTryAgain"),
            _ => Strings.Get("LicenseOpenAccountSettings"),
        };
    }

    // An account that has paid is never told it needs a paid plan: with no plan to name, the feature is not in its own.
    private static string NeedsPlanTitle(LicenseNotice notice, string feature) => PlanName(notice.Plan) switch
    {
        { } plan => Strings.Format("LicenseNeedsNamedPlan", feature, plan),
        null when notice.Paid => Strings.Format("LicenseNotInPlan", feature),
        null => Strings.Format("LicenseNeedsPlan", feature),
    };

    // Says which page Buy a license opens, as the macOS app's hint does.
    public static string PurchaseHint(PurchasePage page) => page == PurchasePage.Checkout
        ? Strings.Get("PurchaseHintCheckout")
        : Strings.Get("PurchaseHintPricing");

    // Null for a plan this build has no name for.
    private static string? PlanName(string? code) => code switch
    {
        "starter" => Strings.Get("AccountPlanPro"),
        "team" => Strings.Get("AccountPlanTeam"),
        _ => null,
    };
}
