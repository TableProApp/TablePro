using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Editor.Model;
using TablePro.Interop;

namespace TablePro.App.Views;

// Where a saved query landed, so the pane can open its folder.
internal sealed record SavedQueryPlace(Guid Id, Guid? FolderId);

// A saved query's name, folder, keyword and, when editing, its text, asked in a dialog; the core keeps them.
internal static class SaveQueryDialog
{
    // Null when cancelled, or when another dialog holds the window.
    public static async Task<SavedQueryPlace?> SaveAsync(
        FrameworkElement owner,
        SavedQueries store,
        Guid connectionId,
        string connectionName,
        string sql,
        string? name = null)
    {
        ArgumentNullException.ThrowIfNull(store);
        var draft = new Draft(null, name ?? SavedQueryText.AutoName(sql, Strings.Get("SavedQueryUntitled")), sql, null);
        var folders = await FoldersAsync(store, connectionId).ConfigureAwait(true);
        while (true)
        {
            var answer = await ShowAsync(
                    owner,
                    Strings.Get("SaveQueryTitle"),
                    draft,
                    folders,
                    editsSql: false,
                    keyword => store.CheckKeywordAsync(keyword, connectionId, draft.Id),
                    () => CommitAsync(store, connectionId, connectionName, draft, replace: false))
                .ConfigureAwait(true);
            if (answer == Answer.Saved)
            {
                return draft.Place;
            }

            if (answer == Answer.Cancelled)
            {
                return null;
            }

            // WinUI shows one dialog at a time, so the question comes once the first has closed; Cancel goes back to it.
            if (!await ConfirmReplaceAsync(owner, draft.Name).ConfigureAwait(true))
            {
                continue;
            }

            try
            {
                if (await CommitAsync(store, connectionId, connectionName, draft, replace: true).ConfigureAwait(true))
                {
                    return draft.Place;
                }
            }
            catch (TableProException exception)
            {
                draft.Error = Strings.Error(exception.Error);
            }
        }
    }

    // Writes only what changed, each by the query's id: the name, the text, the keyword, then the folder.
    public static async Task<SavedQueryPlace?> EditAsync(
        FrameworkElement owner,
        SavedQueries store,
        Guid connectionId,
        string connectionName,
        SavedQuery query)
    {
        ArgumentNullException.ThrowIfNull(store);
        ArgumentNullException.ThrowIfNull(query);
        var draft = new Draft(query.Id, query.Name, query.Sql, query.FolderId, query.Keyword);
        var folders = await FoldersAsync(store, connectionId).ConfigureAwait(true);
        var answer = await ShowAsync(
                owner,
                Strings.Get("EditSavedQueryTitle"),
                draft,
                folders,
                editsSql: true,
                keyword => store.CheckKeywordAsync(keyword, connectionId, draft.Id),
                () => CommitAsync(store, connectionId, connectionName, draft, replace: true))
            .ConfigureAwait(true);
        return answer == Answer.Saved ? draft.Place : null;
    }

    // A team's query, changed where it is (docs/decisions/0064-moving-saved-queries.md). Both null when canceled; Kept is
    // the person's own copy of a query the team no longer has.
    public static async Task<(TeamSaveOutcome? Outcome, SavedQueryPlace? Kept)> EditTeamAsync(
        FrameworkElement owner,
        SavedQueries? store,
        Guid connectionId,
        string connectionName,
        TeamLibraryModel library,
        TeamQuery query)
    {
        ArgumentNullException.ThrowIfNull(library);
        ArgumentNullException.ThrowIfNull(query);
        var opened = TeamQueryOrigin.Of(query).Edit();
        var folders = library.Team(query.Team) is { } team ? QueryLibraryTree.Folders(team) : [];
        var held = folders.FirstOrDefault(each =>
            string.Equals(each.Id, query.FolderId, StringComparison.OrdinalIgnoreCase)).Choice?.Id;
        var draft = new Draft(Guid.Empty, query.Name, query.Sql, held, query.Keyword);
        TeamSaveOutcome? outcome = null;
        var sent = false;

        // A teammate may use the keyword too, so one of the person's own queries having it is no reason to refuse.
        async Task<KeywordCheck> CheckAsync(string keyword)
        {
            var check = store is null
                ? new KeywordCheck(KeywordCheckKind.Valid)
                : await store.CheckKeywordAsync(keyword, connectionId, null).ConfigureAwait(true);
            return check.Kind == KeywordCheckKind.Taken ? new KeywordCheck(KeywordCheckKind.Valid) : check;
        }

        (TeamQueryEdit, TeamQueryEdit)? Edited()
        {
            var folder = draft.FolderChosen
                ? folders.FirstOrDefault(each => each.Choice.Id == draft.FolderId).Id
                : query.FolderId;
            var edited = opened with
            {
                Name = draft.Name,
                // The box has its own line breaks and trims, which are no change of the text.
                Query = draft.Sql == TextDocument.Normalize(query.Sql).Trim() ? query.Sql : draft.Sql,
                Keyword = draft.Keyword.Length == 0 ? null : draft.Keyword,
                FolderId = folder,
            };
            // After a refusal the library has what this dialog sent, so every field is the person's own by then.
            var (over, first) = library.Over(query.Team, opened, edited);
            var again = sent;
            sent = true;
            return (over, again ? edited : first);
        }

        async Task<bool> CommitAsync()
        {
            outcome = await library.SaveQueryAsync(query.Team, Edited).ConfigureAwait(true);
            return outcome switch
            {
                TeamSaveOutcome.Failed { Code: TeamLibraryModel.ItemGone } => true,
                // The dialog stays with what was typed, which nothing else holds.
                TeamSaveOutcome.Failed failed => throw new TableProException(
                    new CoreError(failed.Code, [failed.Code], failed.Code, null, null)),
                TeamSaveOutcome.Cancelled => throw new TableProException(KeyErrors.Cancelled),
                _ => true,
            };
        }

        while (true)
        {
            var answer = await ShowAsync(
                    owner,
                    Strings.Get("EditSavedQueryTitle"),
                    draft,
                    [.. folders.Select(each => each.Choice)],
                    editsSql: true,
                    CheckAsync,
                    CommitAsync,
                    error => QueryMoveText.SaveFailure(error.Code))
                .ConfigureAwait(true);
            if (answer != Answer.Saved)
            {
                return (null, null);
            }

            if (outcome is not TeamSaveOutcome.Failed gone)
            {
                return (outcome, null);
            }

            // WinUI shows one dialog at a time, so the offer comes once this one closed, and Cancel goes back to it.
            if (await QueryMoveDialogs.SaveFailedAsync(owner, query.Name, gone.Code, store is not null).ConfigureAwait(true)
                && store is not null
                && await SaveAsync(owner, store, connectionId, connectionName, draft.Sql, draft.Name).ConfigureAwait(true)
                    is { } kept)
            {
                return (null, kept);
            }
        }
    }

    // A refusal from apply shows under the box and keeps the dialog open.
    public static async Task<bool> AskNameAsync(
        FrameworkElement owner,
        string title,
        string name,
        string action,
        Func<string, Task> apply)
    {
        ArgumentNullException.ThrowIfNull(owner);
        ArgumentNullException.ThrowIfNull(apply);
        var box = NameBox(name, "NameDialogBox");
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = box,
            PrimaryButtonText = action,
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
            IsPrimaryButtonEnabled = !string.IsNullOrWhiteSpace(name),
        };
        box.TextChanged += (_, _) => dialog.IsPrimaryButtonEnabled = !string.IsNullOrWhiteSpace(box.Text);
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            try
            {
                await apply(box.Text.Trim()).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                args.Cancel = true;
                box.Description = Strings.Error(exception.Error);
            }
            finally
            {
                deferral.Complete();
            }
        };
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // Enter cancels, as every question that removes something does.
    public static async Task<bool> ConfirmDeleteAsync(FrameworkElement owner, string title, string message)
    {
        ArgumentNullException.ThrowIfNull(owner);
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = new TextBlock { Text = message, TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = Strings.Get("DeleteButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    // False when another query has the name and replace is false; nothing is written then.
    private static async Task<bool> CommitAsync(
        SavedQueries store,
        Guid connectionId,
        string connectionName,
        Draft draft,
        bool replace)
    {
        if (draft.Id is not { } id)
        {
            if (await store.SaveAsync(connectionId, connectionName, draft.Name, draft.Sql, replace).ConfigureAwait(true)
                is not { } added)
            {
                return false;
            }

            // A failed move after this leaves the query saved, so a second try only moves it.
            draft.Id = id = added;
            draft.StoredName = draft.Name;
            draft.StoredSql = draft.Sql;
            if (replace)
            {
                // A replaced query keeps its place unless another folder was picked.
                var held = (await store.GetAsync(connectionId).ConfigureAwait(true)).Queries
                    .FirstOrDefault(query => query.Id == added);
                draft.StoredFolder = held?.FolderId;
                if (!draft.FolderChosen)
                {
                    draft.FolderId = draft.StoredFolder;
                }
            }
        }
        else
        {
            if (!string.Equals(draft.Name, draft.StoredName, StringComparison.Ordinal))
            {
                await store.RenameAsync(id, draft.Name).ConfigureAwait(true);
                draft.StoredName = draft.Name;
            }

            if (!string.Equals(draft.Sql, draft.StoredSql, StringComparison.Ordinal))
            {
                await store.SetSqlAsync(id, draft.Sql).ConfigureAwait(true);
                draft.StoredSql = draft.Sql;
            }
        }

        if (!string.Equals(draft.Keyword, draft.StoredKeyword, StringComparison.Ordinal))
        {
            await store.SetKeywordAsync(id, draft.Keyword).ConfigureAwait(true);
            draft.StoredKeyword = draft.Keyword;
        }

        if (draft.FolderId != draft.StoredFolder)
        {
            await store.MoveAsync(id, draft.FolderId).ConfigureAwait(true);
            draft.StoredFolder = draft.FolderId;
        }

        return true;
    }

    private static async Task<Answer> ShowAsync(
        FrameworkElement owner,
        string title,
        Draft draft,
        IReadOnlyList<SavedQueryFolderChoice> folders,
        bool editsSql,
        Func<string, Task<KeywordCheck>> checkKeyword,
        Func<Task<bool>> commit,
        Func<CoreError, string>? word = null)
    {
        var content = new StackPanel { Spacing = 12, MinWidth = 360 };
        var error = new InfoBar
        {
            Severity = InfoBarSeverity.Error,
            IsClosable = false,
            IsOpen = draft.Error is not null,
            Message = draft.Error ?? string.Empty,
            Visibility = draft.Error is null ? Visibility.Collapsed : Visibility.Visible,
        };
        AutomationProperties.SetAutomationId(error, "SaveQueryError");
        content.Children.Add(error);

        var name = NameBox(draft.Name, "SavedQueryNameBox");
        content.Children.Add(name);

        // Only a connection with folders is asked where the query goes.
        ComboBox? folder = null;
        if (folders.Count > 0)
        {
            folder = FolderBox(folders, draft.FolderId);
            folder.SelectionChanged += (_, _) => draft.FolderChosen = true;
            content.Children.Add(folder);
        }

        var keyword = new TextBox
        {
            Header = Strings.Get("SavedQueryKeywordHeader"),
            PlaceholderText = Strings.Get("SavedQueryKeywordPlaceholder"),
            Text = draft.Keyword,
            IsSpellCheckEnabled = false,
        };
        AutomationProperties.SetAutomationId(keyword, "SavedQueryKeywordBox");
        AutomationProperties.SetName(keyword, Strings.Get("SavedQueryKeywordHeader"));
        content.Children.Add(keyword);
        content.Children.Add(new TextBlock
        {
            Text = Strings.Format("SavedQueryKeywordHelp", "${1:name}", ";;"),
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["SecondaryCaptionTextBlockStyle"],
        });

        TextBox? sql = null;
        if (editsSql)
        {
            sql = new TextBox
            {
                Header = Strings.Get("SavedQuerySqlHeader"),
                // Before Text, which a box that takes no line break cuts at the first one.
                AcceptsReturn = true,
                Text = draft.Sql,
                TextWrapping = TextWrapping.NoWrap,
                IsSpellCheckEnabled = false,
                FontFamily = new FontFamily("Cascadia Mono, Consolas, Courier New"),
                Height = 200,
            };
            ScrollViewer.SetHorizontalScrollBarVisibility(sql, ScrollBarVisibility.Auto);
            ScrollViewer.SetVerticalScrollBarVisibility(sql, ScrollBarVisibility.Auto);
            AutomationProperties.SetAutomationId(sql, "SavedQuerySqlBox");
            AutomationProperties.SetName(sql, Strings.Get("SavedQuerySqlHeader"));
            content.Children.Add(sql);
        }

        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = title,
            Content = content,
            PrimaryButtonText = Strings.Get("SaveQueryAction"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Primary,
        };
        var keywordCheck = new KeywordCheck(KeywordCheckKind.Valid);
        void Validate() => dialog.IsPrimaryButtonEnabled = !string.IsNullOrWhiteSpace(name.Text)
            && (sql is null || !string.IsNullOrWhiteSpace(sql.Text)) && !keywordCheck.Refuses;
        name.TextChanged += (_, _) => Validate();
        // As the macOS field checks it, as it is typed; only the newest answer shows.
        var asked = 0;
        keyword.TextChanged += async (_, _) =>
        {
            var question = ++asked;
            var typed = keyword.Text;
            KeywordCheck check;
            try
            {
                check = await checkKeyword(typed).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                // A store that cannot be read leaves the refusal to the save.
                check = new KeywordCheck(KeywordCheckKind.Valid);
            }

            if (question != asked)
            {
                return;
            }

            keywordCheck = check;
            keyword.Description = KeywordNote(check, typed.Trim());
            Validate();
        };
        if (sql is not null)
        {
            sql.TextChanged += (_, _) => Validate();
        }

        Validate();
        var taken = false;
        dialog.PrimaryButtonClick += async (_, args) =>
        {
            var deferral = args.GetDeferral();
            draft.Name = name.Text.Trim();
            // A folder the list does not hold yet shows as No Folder, so only a pick moves the query.
            if (folder is not null && draft.FolderChosen)
            {
                draft.FolderId = (folder.SelectedItem as ComboBoxItem)?.Tag as Guid?;
            }

            if (sql is not null)
            {
                // A TextBox keeps its line breaks as CR.
                draft.Sql = TextDocument.Normalize(sql.Text).Trim();
            }

            draft.Keyword = keyword.Text.Trim();

            try
            {
                taken = !await commit().ConfigureAwait(true);
                draft.Error = null;
            }
            catch (TableProException exception)
            {
                args.Cancel = true;
                draft.Error = (word ?? Strings.Error)(exception.Error);
                error.Message = draft.Error;
                error.Visibility = Visibility.Visible;
                // Narrator reads an InfoBar when it opens, not when its text changes.
                error.IsOpen = false;
                error.IsOpen = true;
            }
            finally
            {
                deferral.Complete();
            }
        };
        var result = await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true);
        if (result != ContentDialogResult.Primary)
        {
            return Answer.Cancelled;
        }

        return taken ? Answer.Taken : Answer.Saved;
    }

    // Null for a keyword with nothing to say; a refusal in the error color, a shadowed SQL word in the caution color.
    private static TextBlock? KeywordNote(KeywordCheck check, string typed)
    {
        var (text, style) = check.Kind switch
        {
            KeywordCheckKind.HasWhitespace => (Strings.Get("SavedQueryKeywordSpaces"), ThemedStyles.CriticalText),
            KeywordCheckKind.Invalid => (Strings.Plural("SavedQueryKeywordTooLong", check.Max, check.Max), ThemedStyles.CriticalText),
            KeywordCheckKind.Taken => (Strings.Get("SavedQueryKeywordTaken"), ThemedStyles.CriticalText),
            KeywordCheckKind.ShadowsSqlWord =>
                (Strings.Format("SavedQueryKeywordShadows", typed.ToUpperInvariant()), ThemedStyles.CautionText),
            _ => (string.Empty, (Style?)null),
        };
        if (text.Length == 0)
        {
            return null;
        }

        var note = new TextBlock
        {
            Text = text,
            TextWrapping = TextWrapping.Wrap,
            Style = style,
        };
        AutomationProperties.SetAutomationId(note, "SavedQueryKeywordNote");
        AutomationProperties.SetLiveSetting(note, Microsoft.UI.Xaml.Automation.Peers.AutomationLiveSetting.Polite);
        return note;
    }

    private static TextBox NameBox(string name, string automationId)
    {
        var box = new TextBox
        {
            Header = Strings.Get("SavedQueryNameHeader"),
            Text = name,
            SelectionStart = 0,
            SelectionLength = name.Length,
        };
        AutomationProperties.SetAutomationId(box, automationId);
        AutomationProperties.SetName(box, Strings.Get("SavedQueryNameHeader"));
        return box;
    }

    // Each folder by its path, indented under the one above it.
    private static ComboBox FolderBox(IReadOnlyList<SavedQueryFolderChoice> folders, Guid? selected)
    {
        var box = new ComboBox { Header = Strings.Get("SavedQueryFolderHeader"), HorizontalAlignment = HorizontalAlignment.Stretch };
        box.Items.Add(new ComboBoxItem { Content = Strings.Get("SavedQueryNoFolder") });
        box.SelectedIndex = 0;
        foreach (var choice in folders)
        {
            var item = new ComboBoxItem
            {
                Content = choice.Path,
                Tag = choice.Id,
                Padding = new Thickness(11 + (choice.Depth * 16), 5, 11, 7),
            };
            AutomationProperties.SetName(item, choice.Path);
            box.Items.Add(item);
            if (choice.Id == selected)
            {
                box.SelectedItem = item;
            }
        }

        AutomationProperties.SetAutomationId(box, "SavedQueryFolderBox");
        AutomationProperties.SetName(box, Strings.Get("SavedQueryFolderHeader"));
        return box;
    }

    // A list that cannot be read leaves the picker out; the save itself still says what went wrong.
    private static async Task<IReadOnlyList<SavedQueryFolderChoice>> FoldersAsync(SavedQueries store, Guid connectionId)
    {
        try
        {
            return SavedQueryTree.Folders(await store.GetAsync(connectionId).ConfigureAwait(true));
        }
        catch (TableProException)
        {
            return [];
        }
    }

    private static async Task<bool> ConfirmReplaceAsync(FrameworkElement owner, string name)
    {
        var dialog = new ContentDialog
        {
            RequestedTheme = owner.ActualTheme,
            Title = Strings.Format("ReplaceSavedQueryTitle", name),
            Content = new TextBlock { Text = Strings.Get("ReplaceSavedQueryMessage"), TextWrapping = TextWrapping.Wrap },
            PrimaryButtonText = Strings.Get("ReplaceButton"),
            CloseButtonText = Strings.Get("Cancel"),
            DefaultButton = ContentDialogButton.Close,
        };
        return await WindowDialogs.ShowAsync(dialog, owner).ConfigureAwait(true) == ContentDialogResult.Primary;
    }

    private enum Answer
    {
        Cancelled,
        Saved,
        Taken,
    }

    // What the dialog shows again after the replace question, and what the store holds so far.
    private sealed class Draft(Guid? id, string name, string sql, Guid? folderId, string? keyword = null)
    {
        public Guid? Id { get; set; } = id;

        public string Name { get; set; } = name;

        public string Sql { get; set; } = sql;

        public Guid? FolderId { get; set; } = folderId;

        // No folder is also the box's start, so only a pick tells a move to the top level from no choice.
        public bool FolderChosen { get; set; }

        public string StoredName { get; set; } = name;

        public string StoredSql { get; set; } = sql;

        // Empty for none, which clears a stored one.
        public string Keyword { get; set; } = keyword ?? string.Empty;

        public string StoredKeyword { get; set; } = keyword ?? string.Empty;

        // A new query starts at the top level, so it moves only when a folder was picked.
        public Guid? StoredFolder { get; set; } = id is null ? null : folderId;

        public string? Error { get; set; }

        public SavedQueryPlace? Place => Id is { } saved ? new SavedQueryPlace(saved, FolderId) : null;
    }
}
