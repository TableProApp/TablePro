using TablePro.Interop;

namespace TablePro.App.Services;

internal static class ConnectionWarningText
{
    public static string For(ConnectionWarning warning) => warning switch
    {
        ConnectionWarning.EncryptionKeyNotUsed => Strings.Get("WarningKeyNotUsed"),
        ConnectionWarning.TlsNotUsed => Strings.Get("WarningTlsNotUsed"),
        ConnectionWarning.PasswordExpires { Days: null } => Strings.Get("WarningPasswordExpiresSoon"),
        ConnectionWarning.PasswordExpires { Days: 0 } => Strings.Get("WarningPasswordExpiresToday"),
        ConnectionWarning.PasswordExpires { Days: { } days } => Strings.Plural("WarningPasswordExpires", days, days),
        _ => throw new ArgumentOutOfRangeException(nameof(warning), warning, null),
    };
}
