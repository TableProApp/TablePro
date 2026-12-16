using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

internal static partial class Mapping
{
    public static Native.TerminalSize TerminalSize(TerminalSize size) => new(
        checked((ushort)Math.Max(1, size.Columns)),
        checked((ushort)Math.Max(1, size.Rows)),
        (uint)Math.Max(0, size.CellWidth),
        (uint)Math.Max(0, size.CellHeight));

    public static Native.TerminalTheme TerminalTheme(TerminalTheme theme) => new(
        TerminalColor(theme.Foreground),
        TerminalColor(theme.Background),
        theme.Cursor is { } cursor ? TerminalColor(cursor) : null,
        [.. theme.Palette.Take(16).Select(TerminalColor)]);

    public static Native.TerminalEnvVar[] TerminalEnvironment(IReadOnlyDictionary<string, string> variables) =>
        [.. variables.Select(variable => new Native.TerminalEnvVar(variable.Key, variable.Value))];

    public static TerminalEvent TerminalEvent(Native.TerminalEvent native) => native switch
    {
        Native.TerminalEvent.TitleChanged title => new TerminalEvent.TitleChanged(title.Title),
        Native.TerminalEvent.WorkingDirectory folder => new TerminalEvent.WorkingDirectoryChanged(folder.Uri),
        Native.TerminalEvent.Bell => new TerminalEvent.Bell(),
        Native.TerminalEvent.ClipboardWrite write => new TerminalEvent.ClipboardWrite(write.Text, write.Primary),
        Native.TerminalEvent.Notification notice => new TerminalEvent.Notification(notice.Title, notice.Body),
        Native.TerminalEvent.Exited exited => new TerminalEvent.Exited(exited.ExitCode, exited.ExitSignal),
        _ => new TerminalEvent.Redraw(),
    };

    public static Native.TerminalKeyEvent TerminalKey(TerminalKey key) => new(
        key.Key,
        key.Modifiers,
        key.ConsumedModifiers,
        key.Action switch
        {
            TerminalKeyAction.Repeat => Native.TerminalKeyAction.Repeat,
            TerminalKeyAction.Release => Native.TerminalKeyAction.Release,
            _ => Native.TerminalKeyAction.Press,
        },
        key.Text,
        key.Unshifted is >= 0 and var unshifted ? (uint)unshifted : null,
        false,
        key.Win32 is { } win32
            ? new Native.TerminalWin32Key(win32.VirtualKey, win32.ScanCode, win32.Extended, win32.Character)
            : null);

    public static Native.TerminalMouseEvent TerminalMouse(TerminalMouse mouse) => new(
        mouse.Action switch
        {
            TerminalMouseAction.Release => Native.TerminalMouseAction.Release,
            TerminalMouseAction.Motion => Native.TerminalMouseAction.Motion,
            _ => Native.TerminalMouseAction.Press,
        },
        mouse.Button switch
        {
            TerminalMouseButton.Left => Native.TerminalMouseButton.Left,
            TerminalMouseButton.Right => Native.TerminalMouseButton.Right,
            TerminalMouseButton.Middle => Native.TerminalMouseButton.Middle,
            TerminalMouseButton.Four => Native.TerminalMouseButton.Four,
            TerminalMouseButton.Five => Native.TerminalMouseButton.Five,
            TerminalMouseButton.Six => Native.TerminalMouseButton.Six,
            TerminalMouseButton.Seven => Native.TerminalMouseButton.Seven,
            _ => null,
        },
        mouse.Modifiers,
        mouse.X,
        mouse.Y);

    public static Native.TerminalSurface TerminalSurface(TerminalSurface surface) => new(
        (uint)Math.Max(0, surface.Width),
        (uint)Math.Max(0, surface.Height),
        (uint)Math.Max(0, surface.CellWidth),
        (uint)Math.Max(0, surface.CellHeight),
        (uint)Math.Max(0, surface.PaddingTop),
        (uint)Math.Max(0, surface.PaddingBottom),
        (uint)Math.Max(0, surface.PaddingLeft),
        (uint)Math.Max(0, surface.PaddingRight));

    public static Native.TerminalScroll Scroll(TerminalScroll scroll) => scroll switch
    {
        TerminalScroll.Top => new Native.TerminalScroll.Top(),
        TerminalScroll.Delta delta => new Native.TerminalScroll.Delta(delta.Rows),
        TerminalScroll.Row row => new Native.TerminalScroll.Row((ulong)Math.Max(0, row.Index)),
        TerminalScroll.Prompt prompt => new Native.TerminalScroll.Prompt(prompt.Count),
        _ => new Native.TerminalScroll.Bottom(),
    };

    public static Native.TerminalCellPoint TerminalPoint(TerminalCell cell) =>
        new((ushort)Math.Clamp(cell.X, 0, ushort.MaxValue), (uint)Math.Max(0, cell.Y));

    public static TerminalSearchState TerminalSearchState(Native.TerminalSearchState state) =>
        new((long)state.Total, state.Selected is { } selected ? (long)selected : null, state.Pending);

    public static TerminalSearchMatch TerminalSearchMatch(Native.TerminalSearchMatch found) => new(
        (long)found.Index,
        (long)found.Total,
        found.Start is { } start ? new TerminalCell(start.X, (int)start.Y) : null,
        found.End is { } end ? new TerminalCell(end.X, (int)end.Y) : null);

    public static Native.TerminalTextRange TextRange(TerminalTextRange range) => range switch
    {
        TerminalTextRange.Scrollback => Native.TerminalTextRange.Scrollback,
        TerminalTextRange.Selection => Native.TerminalTextRange.Selection,
        _ => Native.TerminalTextRange.Viewport,
    };

    public static TerminalClientOffer TerminalOffer(Native.TerminalCliOffer offer) => new(
        offer.Engine switch
        {
            Native.TerminalCliEngine.MySql => TerminalClientEngine.MySql,
            Native.TerminalCliEngine.MariaDb => TerminalClientEngine.MariaDb,
            Native.TerminalCliEngine.Sqlite => TerminalClientEngine.Sqlite,
            Native.TerminalCliEngine.Redis => TerminalClientEngine.Redis,
            Native.TerminalCliEngine.MongoDb => TerminalClientEngine.MongoDb,
            Native.TerminalCliEngine.ClickHouse => TerminalClientEngine.ClickHouse,
            Native.TerminalCliEngine.SqlServer => TerminalClientEngine.SqlServer,
            Native.TerminalCliEngine.Oracle => TerminalClientEngine.Oracle,
            _ => TerminalClientEngine.Postgres,
        },
        [.. offer.Names],
        offer.Route switch
        {
            Native.TerminalCliRoute.SshTunnel => TerminalRoute.SshTunnel,
            Native.TerminalCliRoute.Socks => TerminalRoute.Socks,
            Native.TerminalCliRoute.CloudSql => TerminalRoute.CloudSql,
            Native.TerminalCliRoute.Cloudflare => TerminalRoute.Cloudflare,
            Native.TerminalCliRoute.TunnelCommand => TerminalRoute.TunnelCommand,
            Native.TerminalCliRoute.RemoteFile => TerminalRoute.RemoteFile,
            _ => TerminalRoute.Direct,
        },
        TerminalGate(offer.Gate))
    {
        RunsFiles = offer.RunsFiles,
        Family = offer.Family,
        Relayed = offer.Relayed,
    };

    // No schema: a Windows tab picks a database alone.
    public static Native.TerminalCliScript? TerminalScript(TerminalScript? script) =>
        script is null ? null : new Native.TerminalCliScript(script.Sql, script.Database, null);

    public static TerminalClientGate TerminalGate(Native.TerminalCliGate gate) => gate switch
    {
        Native.TerminalCliGate.Confirm confirm => new TerminalClientGate.Confirm(confirm.AsksForProof),
        Native.TerminalCliGate.Refuse => TerminalClientGate.Refuse.Instance,
        _ => TerminalClientGate.Run.Instance,
    };

    public static TerminalFailure TerminalFailure(Native.TerminalFailureInfo info) => new(
        info.Field switch
        {
            null => null,
            Native.TerminalCliField.Host => TerminalField.Host,
            Native.TerminalCliField.User => TerminalField.User,
            Native.TerminalCliField.Database => TerminalField.Database,
            Native.TerminalCliField.Password => TerminalField.Password,
            Native.TerminalCliField.ServerName => TerminalField.ServerName,
            Native.TerminalCliField.CaFile => TerminalField.CaFile,
            Native.TerminalCliField.ClientCert => TerminalField.ClientCert,
            Native.TerminalCliField.ClientKey => TerminalField.ClientKey,
            Native.TerminalCliField.RootsFile => TerminalField.RootsFile,
            _ => TerminalField.CredentialFolder,
        },
        info.Client switch
        {
            null => null,
            Native.TerminalCliClient.Psql => TerminalClientName.Psql,
            Native.TerminalCliClient.MySql => TerminalClientName.MySql,
            Native.TerminalCliClient.MariaDb => TerminalClientName.MariaDb,
            Native.TerminalCliClient.MySqlUnidentified => TerminalClientName.MySqlUnidentified,
            Native.TerminalCliClient.RedisCli => TerminalClientName.RedisCli,
            Native.TerminalCliClient.Mongosh => TerminalClientName.Mongosh,
            Native.TerminalCliClient.ClickHouseClient => TerminalClientName.ClickHouseClient,
            Native.TerminalCliClient.Sqlcmd => TerminalClientName.Sqlcmd,
            Native.TerminalCliClient.SqlcmdUnidentified => TerminalClientName.SqlcmdUnidentified,
            Native.TerminalCliClient.Sqlplus => TerminalClientName.Sqlplus,
            _ => TerminalClientName.Sqlite3,
        },
        info.LimitBytes is { } limit ? (long)Math.Min(limit, long.MaxValue) : null,
        info.TlsMode is { } mode ? Tls(mode) : null);

    private static Native.TerminalColor TerminalColor(TerminalColor color) => new(color.Red, color.Green, color.Blue);
}
