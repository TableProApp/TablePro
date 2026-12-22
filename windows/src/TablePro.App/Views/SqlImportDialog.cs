using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App.Views;

// Import SQL file as the Linux app has it: the file and the options, then its progress with Stop, then what it did.
// One dialog for the three, so the import is never out of sight while it writes; it cannot close while the file runs.
internal sealed class SqlImportDialog
{
    private const double FailuresHeight = 280;

    private readonly ContentDialog _dialog;
    private readonly ScrollViewer _content = new() { MaxHeight = 480 };
    private readonly CheckBox _stopOnError = new() { IsChecked = true };
    private readonly CheckBox? _oneTransaction;
    private readonly ProgressBar _progress = new() { Maximum = 1 };
    private readonly TextBlock _counts = new() { TextWrapping = TextWrapping.Wrap };
    private readonly DatabaseSession _session;
    private readonly string _path;
    private readonly string _name;
    private readonly long _size;
    private readonly string? _database;
    private readonly SqlTransfer _transfer;
    private readonly CancellationTokenSource _stop;
    private Stage _stage;
    private Task? _import;
    private SqlImportSummary? _summary;
    private string _details = string.Empty;

    private SqlImportDialog(
        FrameworkElement owner,
        DatabaseSession session,
        string path,
        long size,
        string? database,
        SqlTransfer transfer,
        CancellationTokenSource stop)
    {
        _session = session;
        _path = path;
        _name = Path.GetFileName(path);
        _size = size;
        _database = database;
        _transfer = transfer;
        _stop = stop;
        if (transfer.OneTransaction)
        {
            _oneTransaction = new CheckBox { IsChecked = true };
        }

        _content.Content = Choosing();
        _dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Get("SqlImportTitle"),
            Content = _content,
            PrimaryButtonText = Strings.Get("SqlImportAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        _dialog.PrimaryButtonClick += OnImport;
        _dialog.SecondaryButtonClick += OnSecondary;
        _dialog.Closing += OnClosing;
    }

    private enum Stage
    {
        Choosing,
        Running,
        Done,
    }

    // Null when the file never started, else what it did. cancellationToken stops it as Stop does, for a window that
    // goes away.
    public static async Task<SqlImportSummary?> RunAsync(
        FrameworkElement owner,
        DatabaseSession session,
        string path,
        long size,
        string? database,
        SqlTransfer transfer,
        CancellationToken cancellationToken)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(transfer);
        if (WindowDialogs.IsOpen(owner.XamlRoot))
        {
            return null;
        }

        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        var dialog = new SqlImportDialog(owner, session, path, size, database, transfer, stop);
        await WindowDialogs.ShowAsync(dialog._dialog, owner, cancellationToken).ConfigureAwait(true);
        if (dialog._import is { } import)
        {
            await import.ConfigureAwait(true);
        }

        return dialog._summary;
    }

    private StackPanel Choosing()
    {
        var panel = new StackPanel { Spacing = 12 };
        var file = new StackPanel();
        file.Children.Add(Named(
            new TextBlock
            {
                Text = _name,
                Style = Resource("BodyStrongTextBlockStyle"),
                TextTrimming = TextTrimming.CharacterEllipsis,
            },
            "SqlImportFile"));
        file.Children.Add(Named(
            new TextBlock { Text = Strings.FileSize(_size), Style = Resource("CaptionTextBlockStyle") },
            "SqlImportFileSize"));
        panel.Children.Add(file);
        var target = _database is null
            ? Strings.Format("SqlImportRunsOn", _session.Name)
            : Strings.Format("SqlImportRunsIn", _session.Name, _database);
        // Safe Mode asks before a write, and Import is that question for the whole file, as on Linux.
        if (_transfer.Import == SaveGate.Confirm)
        {
            target = Strings.Sentences(target, Strings.Format("SqlImportAsksBeforeWrites", _session.Name));
        }

        panel.Children.Add(Named(new TextBlock { Text = target, TextWrapping = TextWrapping.Wrap }, "SqlImportTarget"));
        _stopOnError.Content = Strings.Get("SqlImportStopAtFirstError");
        panel.Children.Add(Option(_stopOnError, "SqlImportStopOnError", "SqlImportStopAtFirstErrorHint"));
        if (_oneTransaction is { } oneTransaction)
        {
            oneTransaction.Content = Strings.Get("SqlImportOneTransaction");
            panel.Children.Add(Option(oneTransaction, "SqlImportOneTransaction", "SqlImportOneTransactionHint"));
            _stopOnError.Checked += (_, _) => oneTransaction.IsEnabled = true;
            _stopOnError.Unchecked += (_, _) => oneTransaction.IsEnabled = false;
        }
        else
        {
            panel.Children.Add(Named(
                new TextBlock
                {
                    Text = Strings.Get("SqlImportCommitsEach"),
                    Style = Resource("CaptionTextBlockStyle"),
                    TextWrapping = TextWrapping.Wrap,
                },
                "SqlImportCommitsEach"));
        }

        return panel;
    }

    private StackPanel Running()
    {
        var heading = new TextBlock
        {
            Text = Strings.Format("SqlImportRunning", _name),
            Style = Resource("BodyStrongTextBlockStyle"),
            TextTrimming = TextTrimming.CharacterEllipsis,
        };
        AutomationProperties.SetName(_progress, heading.Text);
        _counts.Style = Resource("CaptionTextBlockStyle");
        var panel = new StackPanel { Spacing = 12, MinWidth = 360 };
        panel.Children.Add(Named(heading, "SqlImportHeading"));
        panel.Children.Add(Named(_progress, "SqlImportProgress"));
        panel.Children.Add(Named(_counts, "SqlImportCounts"));
        return panel;
    }

    private static StackPanel Done(string text, IReadOnlyList<SqlImportFailure> failures)
    {
        var panel = new StackPanel { Spacing = 12 };
        panel.Children.Add(Named(
            new TextBlock { Text = text, TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true },
            "SqlImportSummary"));
        if (failures.Count == 0)
        {
            return panel;
        }

        var list = new StackPanel { Spacing = 8 };
        foreach (var failure in failures)
        {
            var row = new StackPanel();
            row.Children.Add(new TextBlock
            {
                Text = Strings.Format("SqlImportLine", failure.Line),
                Style = Resource("BodyStrongTextBlockStyle"),
            });
            row.Children.Add(new TextBlock
            {
                Text = Fault(failure.Fault),
                TextWrapping = TextWrapping.Wrap,
                IsTextSelectionEnabled = true,
            });
            list.Children.Add(row);
        }

        panel.Children.Add(new TextBlock
        {
            Text = Strings.Get("SqlImportFailures"),
            Style = Resource("BodyStrongTextBlockStyle"),
        });
        panel.Children.Add(Named(
            new ScrollViewer { Content = list, MaxHeight = FailuresHeight },
            "SqlImportFailures",
            Strings.Get("SqlImportFailures")));
        return panel;
    }

    private void OnImport(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        // The dialog stays up for the progress and the summary.
        args.Cancel = true;
        if (_stage != Stage.Choosing)
        {
            return;
        }

        var options = SqlImportForm.Options(
            _stopOnError.IsChecked == true, _oneTransaction?.IsChecked == true, _transfer);
        _stage = Stage.Running;
        _content.Content = Running();
        ShowProgress(new SqlImportProgress(0, 0, 0));
        _dialog.PrimaryButtonText = string.Empty;
        _dialog.CloseButtonText = string.Empty;
        _dialog.SecondaryButtonText = Strings.Get("SqlImportStop");
        _dialog.DefaultButton = ContentDialogButton.None;
        _import = ImportAsync(options);
    }

    private async Task ImportAsync(SqlImportOptions options)
    {
        // Reported on this thread, so the bar and the counts follow the file as it runs.
        var progress = new Progress<SqlImportProgress>(ShowProgress);
        try
        {
            var report = await _session.ImportSqlFileAsync(
                    _path, options, _database, confirmed: _transfer.Import == SaveGate.Confirm, progress, _stop.Token)
                .ConfigureAwait(true);
            ShowReport(SqlImportSummary.For(report));
        }
        catch (TableProException exception)
        {
            ShowFailure(Strings.Get("SqlImportFailed"), Strings.Error(exception.Error));
        }
        catch (OperationCanceledException)
        {
            // Stopped before the file opened, so nothing ran.
            ShowFailure(Strings.Get("SqlImportStopped"), Strings.Get("SqlImportNothingRan"));
        }
        catch (ObjectDisposedException)
        {
            ShowFailure(Strings.Get("SqlImportFailed"), Strings.Get("Error_operation_closed"));
        }
    }

    private void ShowProgress(SqlImportProgress progress)
    {
        if (_stage != Stage.Running)
        {
            return;
        }

        if (SqlImportForm.Fraction(progress.BytesRead, _size) is { } fraction)
        {
            _progress.IsIndeterminate = false;
            _progress.Value = fraction;
        }
        else
        {
            _progress.IsIndeterminate = true;
        }

        if (!_stop.IsCancellationRequested)
        {
            _counts.Text = Counts(progress.Statements, progress.Failed);
        }
    }

    private void ShowReport(SqlImportSummary summary)
    {
        _summary = summary;
        var report = summary.Report;
        _details = Details(report);
        var title = summary.Outcome switch
        {
            SqlImportOutcome.Finished => Strings.Get("SqlImportFinished"),
            SqlImportOutcome.FinishedWithErrors => Strings.Get("SqlImportFinishedWithErrors"),
            SqlImportOutcome.Stopped => Strings.Get("SqlImportStopped"),
            _ => Strings.Get("SqlImportFailed"),
        };
        Finish(title, string.Join(Environment.NewLine, Lines(summary)), summary.Listed);
    }

    private void ShowFailure(string title, string message) => Finish(title, message, []);

    private void Finish(string title, string text, IReadOnlyList<SqlImportFailure> failures)
    {
        _stage = Stage.Done;
        _dialog.Title = title;
        _content.Content = Done(text, failures);
        _dialog.SecondaryButtonText = failures.Count > 0 ? Strings.Get("SqlImportCopyDetails") : string.Empty;
        _dialog.IsSecondaryButtonEnabled = true;
        _dialog.CloseButtonText = Strings.Get("Close");
        _dialog.DefaultButton = ContentDialogButton.Close;
    }

    // Stop while the file runs, Copy details once it is done; neither closes the dialog.
    private void OnSecondary(ContentDialog sender, ContentDialogButtonClickEventArgs args)
    {
        args.Cancel = true;
        if (_stage == Stage.Running)
        {
            _dialog.IsSecondaryButtonEnabled = false;
            _counts.Text = Strings.Get("SqlImportStopping");
            _stop.Cancel();
        }
        else if (_stage == Stage.Done)
        {
            AppClipboard.Copy(_details, _content);
        }
    }

    // Escape and the window's own close wait for Stop while the file runs.
    private void OnClosing(ContentDialog sender, ContentDialogClosingEventArgs args)
    {
        if (_stage == Stage.Running)
        {
            args.Cancel = true;
        }
    }

    private static string Counts(long statements, long failed)
    {
        var ran = Strings.Plural("SqlImportRan", statements, statements);
        return failed > 0 ? Strings.Plural("SqlImportRanFailed", failed, ran, failed) : ran;
    }

    // One sentence a line, as the Linux app's summary.
    private static List<string> Lines(SqlImportSummary summary)
    {
        var report = summary.Report;
        var (unit, count) = SqlImportSummary.Elapsed(report.Elapsed);
        var took = unit switch
        {
            ElapsedUnit.UnderASecond => Strings.Get("SqlImportUnderASecond"),
            ElapsedUnit.Seconds => Strings.Plural("SqlImportSeconds", count, count),
            _ => Strings.Plural("SqlImportMinutes", count, count),
        };
        List<string> lines = [Strings.Format("SqlImportTook", Counts(report.Statements, report.Failed), took)];
        switch (report.End)
        {
            case SqlImportEnd.FileError file:
                lines.Add(FileMessage(file));
                break;
            case SqlImportEnd.SessionError session:
                lines.Add(Strings.Error(session.Error));
                break;
            case SqlImportEnd.Stopped when summary.StoppedAt is { } at:
                lines.Add(Strings.Format("SqlImportStoppedAt", at.Line, Fault(at.Fault)));
                break;
            default:
                break;
        }

        var kept = summary.Kept switch
        {
            SqlImportKept.Committed => Strings.Get("SqlImportCommitted"),
            SqlImportKept.RolledBack => Strings.Get("SqlImportRolledBack"),
            SqlImportKept.OpenRolledBack => Strings.Get("SqlImportOpenRolledBack"),
            SqlImportKept.Unknown when summary.TransactionError is { } error =>
                Strings.Format("SqlImportKeptUnknown", Strings.Error(error)),
            SqlImportKept.RanBefore => Strings.Get("SqlImportRanBefore"),
            _ => null,
        };
        if (kept is not null)
        {
            lines.Add(kept);
        }

        if (report.Skipped > 0)
        {
            lines.Add(Strings.Plural("SqlImportSkipped", report.Skipped, report.Skipped));
        }

        return lines;
    }

    // Every failure the report kept, with its statement, for the clipboard.
    private static string Details(SqlImportReport report) => string.Join(
        Environment.NewLine,
        report.Failures.Select(failure => string.Join(
            Environment.NewLine,
            Strings.Format("SqlImportLine", failure.Line),
            Fault(failure.Fault),
            failure.Statement,
            string.Empty)));

    private static string FileMessage(SqlImportEnd.FileError file) => (file.Code, file.Line) switch
    {
        ("sql_file.not_utf8", { } line) => Strings.Format("SqlFileNotUtf8", line),
        ("sql_file.statement_too_long", { } line) => Strings.Format("SqlFileTooLong", line),
        _ => Strings.Error(new CoreError(file.Code, [file.Code], file.Message, null, null)),
    };

    private static string Fault(SqlImportFault fault) => fault switch
    {
        SqlImportFault.Statement statement => Strings.Error(statement.Error),
        SqlImportFault.ClientCommand command => Strings.Format("SqlImportClientCommand", command.Command),
        SqlImportFault.CopyBinary => Strings.Get("SqlImportCopyBinary"),
        _ => Strings.Get("SqlImportFileEndsTransaction"),
    };

    // A style keeps the dialog's own theme, which a brush read from the app's resources in code would not.
    private static Style Resource(string name) => (Style)Application.Current.Resources[name];

    // The hint under the box says what it does, and Narrator reads it as the box's help text.
    private static StackPanel Option(CheckBox box, string automationId, string hint)
    {
        var text = Strings.Get(hint);
        Named(box, automationId);
        AutomationProperties.SetHelpText(box, text);
        var panel = new StackPanel();
        panel.Children.Add(box);
        panel.Children.Add(new TextBlock
        {
            Text = text,
            Style = Resource("CaptionTextBlockStyle"),
            TextWrapping = TextWrapping.Wrap,
            Margin = new Thickness(28, 0, 0, 0),
        });
        return panel;
    }

    private static T Named<T>(T element, string automationId, string? name = null)
        where T : UIElement
    {
        AutomationProperties.SetAutomationId(element, automationId);
        if (name is not null)
        {
            AutomationProperties.SetName(element, name);
        }

        return element;
    }
}
