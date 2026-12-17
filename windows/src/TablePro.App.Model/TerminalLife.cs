using TablePro.Interop;

namespace TablePro.App.Model;

// What a terminal tab shows: its program running, or the pane that says how it ended with Reopen.
public enum TerminalPhase
{
    Starting,
    Running,
    Exited,
    ConnectionLost,
    Failed,
}

// A terminal tab's life (docs/decisions/0048-terminal-tabs.md, Health). A shell lives with its window and never hears
// of the connection's health. A client runs on the connection's own server, so it ends once the connection is offline
// or failed, and waits through a reconnect; Reopen starts it again once the connection is back online. A shell on the
// connection's SSH server ends with its SSH session instead, which the core tells, so the database being away leaves it.
public sealed class TerminalLife(bool client)
{
    public bool IsClient { get; } = client;

    public TerminalPhase Phase { get; private set; } = TerminalPhase.Starting;

    public SessionHealth Health { get; private set; } = new SessionHealth.Online();

    public int? ExitCode { get; private set; }

    public CoreError? Failure { get; private set; }

    public bool CanReopen => Phase is not (TerminalPhase.Starting or TerminalPhase.Running)
        && (!IsClient || Health is SessionHealth.Online);

    public void Started()
    {
        Phase = TerminalPhase.Running;
        ExitCode = null;
        Failure = null;
    }

    // True when the client must stop: its connection is gone, and it was running.
    public bool Heard(SessionHealth health)
    {
        ArgumentNullException.ThrowIfNull(health);
        Health = health;
        // A client still starting waits for an online connection, so a reconnect stops it as an outage does.
        if (IsClient && Phase == TerminalPhase.Starting && health is SessionHealth.Reconnecting)
        {
            Phase = TerminalPhase.ConnectionLost;
            return true;
        }

        if (!IsClient || health is not (SessionHealth.Offline or SessionHealth.Failed))
        {
            return false;
        }

        var running = Phase is TerminalPhase.Starting or TerminalPhase.Running;
        if (running)
        {
            Phase = TerminalPhase.ConnectionLost;
        }

        return running;
    }

    // A program that ended because its connection went keeps the connection's reason.
    public void Exited(int? code)
    {
        if (Phase != TerminalPhase.ConnectionLost)
        {
            Phase = TerminalPhase.Exited;
            ExitCode = code;
        }
    }

    // The core can tell that an SSH shell's connection took it a moment after the shell's own exit.
    public void LostConnection()
    {
        if (Phase is TerminalPhase.Running or TerminalPhase.Exited)
        {
            Phase = TerminalPhase.ConnectionLost;
            ExitCode = null;
        }
    }

    public void FailedToStart(CoreError? error)
    {
        Phase = TerminalPhase.Failed;
        Failure = error;
    }

    public void Reopening() => Phase = TerminalPhase.Starting;

    // A client starts only on a connection that is online; while it is not, the tab waits as one whose connection went.
    public bool CanStart(SessionHealth health)
    {
        ArgumentNullException.ThrowIfNull(health);
        Health = health;
        if (!IsClient || health is SessionHealth.Online)
        {
            return true;
        }

        Phase = TerminalPhase.ConnectionLost;
        return false;
    }
}
