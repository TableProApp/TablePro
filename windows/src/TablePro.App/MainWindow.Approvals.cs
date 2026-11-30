using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using TablePro.App.Model;
using TablePro.App.Services;
using TablePro.Interop;

namespace TablePro.App;

// Another device asking for the account's keys (core ADR 0109): the primary holds the notices, a notification tells a
// request while TablePro is away and a bar on the window in use while it is in front.
public sealed partial class MainWindow
{
    private ApprovalRequestNotices? _approvals;
    private DispatcherQueueTimer? _approvalExpiry;
    private string? _approvalSession;
    // The request this window's bar shows.
    private string? _approvalShown;

    // The primary's alone, once its window is up.
    internal void StartApprovalNotices()
    {
        var notices = new ApprovalRequestNotices(
            _workbench.Sync.GetKeyFlowsAsync, new ApprovalSurfaces(this), () => DateTimeOffset.Now);
        _approvals = notices;
        _approvalSession = _workbench.SignInSession;
        var expiry = DispatcherQueue.CreateTimer();
        expiry.IsRepeating = false;
        expiry.Tick += (_, _) =>
        {
            notices.ExpireDue();
            ReadApprovals();
        };
        _approvalExpiry = expiry;
        notices.Changed += (_, _) => ArmApprovalExpiry();
        _workbench.SyncKeysChanged += OnApprovalKeysChanged;
        _workbench.AccountChanged += OnApprovalKeysChanged;
        ApprovalNotifications.ReviewRequested += OnApprovalReviewRequested;
        Closed += (_, _) =>
        {
            expiry.Stop();
            _workbench.SyncKeysChanged -= OnApprovalKeysChanged;
            _workbench.AccountChanged -= OnApprovalKeysChanged;
            ApprovalNotifications.ReviewRequested -= OnApprovalReviewRequested;
        };
    }

    // Reads only from a service already open; one that opens later raises a key change of its own.
    private void ReadApprovals()
    {
        if (_approvals is { } notices && _workbench.Sync.IsOpen)
        {
            _ = notices.ReadAsync();
        }
    }

    private void OnApprovalKeysChanged(object? sender, EventArgs e)
    {
        if (_approvals is { } notices && _workbench.SignInSession != _approvalSession)
        {
            _approvalSession = _workbench.SignInSession;
            notices.ForgetAccount();
        }

        ReadApprovals();
    }

    private void ArmApprovalExpiry()
    {
        if (_approvalExpiry is not { } timer)
        {
            return;
        }

        timer.Stop();
        if (_approvals?.NextExpiry is { } next)
        {
            var wait = next - DateTimeOffset.Now;
            timer.Interval = wait > TimeSpan.Zero ? wait : TimeSpan.Zero;
            timer.Start();
        }
    }

    private void OnApprovalReviewRequested(object? sender, string request) => ReviewApproval(request);

    // A click on the notification or the bar's Approve: the request's approval, where the words are compared.
    private void ReviewApproval(string request)
    {
        if (!IsPrimary)
        {
            _primary.ReviewApproval(request);
            return;
        }

        Activate();
        ShowAccountKeys();
        _keys?.Review(request);
    }

    private void ShowApprovalBar(ApprovalRequest request)
    {
        _approvalShown = request.Request;
        ApprovalBar.Title = Strings.Format("KeysApproveTitle", KeysText.DeviceName(request.DeviceName));
        ApprovalBar.Message = ApprovalNotifications.Message(request);
        ApprovalBar.IsOpen = true;
    }

    private void CloseApprovalBar(string request)
    {
        if (_approvalShown == request)
        {
            _approvalShown = null;
            ApprovalBar.IsOpen = false;
        }
    }

    private void OnApprovalBarApprove(object sender, RoutedEventArgs e)
    {
        if (_approvalShown is { } request)
        {
            _approvalShown = null;
            ApprovalBar.IsOpen = false;
            ReviewApproval(request);
        }
    }

    // The close button is Not now: the request stays on the End-to-end encryption page. A request that waited behind
    // this one shows next.
    private void OnApprovalBarClosed(InfoBar sender, InfoBarClosedEventArgs args)
    {
        _approvalShown = null;
        if (args.Reason == InfoBarCloseReason.CloseButton)
        {
            _primary.ReadApprovals();
        }
    }

    private sealed class ApprovalSurfaces(MainWindow primary) : IApprovalRequestSurfaces
    {
        public bool IsInFront => primary._windowInUse is not null;

        public bool ShowsRequests =>
            ReferenceEquals(primary._windowInUse, primary)
            && primary._keys is { } keys
            && ReferenceEquals(primary.Rail.Content, keys);

        public bool NotificationsOn => primary._workbench.Settings.NotifyLongWork && FinishNotifications.AreAllowed;

        public bool Notify(ApprovalRequest request) => ApprovalNotifications.Post(request);

        // On the window in use; a spare window is never one the person sees.
        public bool Prompt(ApprovalRequest request)
        {
            if (primary.AllWindows.Any(window => window._approvalShown is not null))
            {
                return false;
            }

            var window = primary._windowInUse is { _isSpare: false } inUse ? inUse : primary;
            window.ShowApprovalBar(request);
            return true;
        }

        public void Withdraw(string request)
        {
            _ = ApprovalNotifications.RemoveAsync(request);
            foreach (var window in primary.AllWindows)
            {
                window.CloseApprovalBar(request);
            }
        }

        public Task<IReadOnlyList<string>> GetShownAsync() => ApprovalNotifications.GetShownAsync();
    }
}
