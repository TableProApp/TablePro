using TablePro.App.Services;
using TablePro.App.Views;

namespace TablePro.App;

// The project menu in each window's menu bar (docs/decisions/0027-connection-projects.md).
public sealed partial class MainWindow
{
    // Built again when the projects or the scope change, in each window's own menu bar.
    private void ShowProjects()
    {
        ProjectMenus.Fill(
            MenuProject.Items,
            _workbench,
            "Menu",
            async () => await NewProjectAsync(),
            async () => await ManageProjectsAsync());
        if (_home is not null && ReferenceEquals(Rail.Content, _home))
        {
            Title = ProjectTitle();
        }
    }

    private void OnProjectChanged(object? sender, EventArgs e) => ShowProjects();

    // The item clicked checked itself; the menu goes back to the project the lists show.
    private void OnScopeReadFailed(object? sender, ScopeReadFailedEventArgs e) => ShowProjects();

    private string ProjectTitle()
    {
        var app = Strings.Get("AppDisplayName");
        var project = _workbench.ActiveProjectRecord?.Name;
        return string.IsNullOrEmpty(project) ? app : $"{app} - {project}";
    }

    private async Task NewProjectAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.NewProjectAsync();
            return;
        }

        ShowHome();
        await _home.NewProjectAsync();
    }

    private async Task ManageProjectsAsync()
    {
        if (_home is null)
        {
            _primary.Activate();
            await _primary.ManageProjectsAsync();
            return;
        }

        ShowHome();
        await _home.ManageProjectsAsync();
    }
}
