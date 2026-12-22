using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.App.Views;
using TablePro.Interop;

namespace TablePro.App;

// The setup guide (docs/decisions/0025-setup-guide-and-shortcut-presets.md).
public sealed partial class MainWindow
{
    // Help > Setup Guide and the Connections page's card open it whatever the library holds (core 0057, G6).
    public void ShowSetupGuide()
    {
        if (_home is null)
        {
            _primary.Activate();
            _primary.ShowSetupGuide();
            return;
        }

        if (_setup is { } shown)
        {
            Show(shown);
            return;
        }

        var importer = new CoreForeignImporter(_workbench.Core, ForeignAppDirs.ForCurrentUser());
        var guide = new SetupGuide(importer);
        var setup = new SetupView(_workbench, this, importer, guide);
        setup.Ended += async (_, ending) => await FinishSetupAsync(setup, ending);
        setup.BackChanged += (_, _) => ShowSetupBack();
        _setup = setup;
        if (Rail.IsPaneVisible)
        {
            // Nothing on the rail stays selected, so Connections leaves the guide as any other item does.
            _choosingRail = true;
            Rail.SelectedItem = null;
            _choosingRail = false;
        }

        Show(setup);
        _ = guide.ProbeAsync(SetupGuide.ProbeLimit);
    }

    // The launch's first read of the library decides whether the guide shows, while the Connections page is in front.
    private async void OnLibraryRead(object? sender, LibrarySnapshot snapshot)
    {
        if (_launchGateAsked)
        {
            return;
        }

        _launchGateAsked = true;
        // A snapshot narrowed to a project counts that project; the guide is for a library with nothing anywhere.
        var connections = snapshot.Connections.Count;
        if (connections == 0 && snapshot.Scope is not null)
        {
            try
            {
                connections = (await _workbench.Library.GetSnapshotAsync().ConfigureAwait(true)).Connections.Count;
            }
            catch (TableProException)
            {
                return;
            }
        }

        var gate = new SetupGate(
            false, true, connections, _workbench.Settings.SetupGuideSeen, LaunchWork: _waitingFiles.Count > 0);
        if (ReferenceEquals(Rail.Content, _home) && SetupGuide.ShouldShow(gate))
        {
            ShowSetupGuide();
        }
    }

    // Finish and Skip: seen first, then the recorded connection, else what the guide's imports wrote.
    private async Task FinishSetupAsync(SetupView setup, SetupEnding ending)
    {
        if (!ReferenceEquals(_setup, setup))
        {
            return;
        }

        _setup = null;
        _workbench.UpdateSettings(settings => settings with { SetupGuideSeen = true });
        setup.Dispose();
        switch (ending)
        {
            case SetupEnding.NewConnection:
                ShowHome();
                NewConnection();
                break;
            case SetupEnding.Sample:
                await OpenSampleAsync();
                break;
            default:
                ShowHome();
                await HandOffAsync(ending);
                break;
        }
    }

    // Open connects, a selection shows checked on the Connections page, none leaves the page as it is.
    private async Task HandOffAsync(SetupEnding ending)
    {
        switch (ending)
        {
            case SetupEnding.Open open:
                try
                {
                    var snapshot = await _workbench.Library.GetSnapshotAsync();
                    if (snapshot.Connections.FirstOrDefault(saved => saved.Id == open.Id) is { } connection)
                    {
                        Connect(connection);
                    }
                }
                catch (TableProException exception)
                {
                    _home?.ShowMessage(Strings.Error(exception.Error), InfoBarSeverity.Error);
                }

                break;
            case SetupEnding.SelectInLibrary select:
                _home?.SelectConnections(select.Ids);
                break;
            default:
                break;
        }
    }

    private static void ShowSetupBack()
    {
    }
}
