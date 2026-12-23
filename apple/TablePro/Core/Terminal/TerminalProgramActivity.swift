import Darwin
import Foundation

// Whether a terminal's program is doing something a close would cut short, read from the kernel, so it needs nothing
// from the shell's own setup. A job in the background doesn't count: many prompts keep a helper of their own there.
enum TerminalProgramActivity {
    struct State: Equatable {
        // A command the program started holds the terminal, as every command a shell runs does.
        let runsAnother: Bool
        // The terminal takes whole lines. A client's line editor turns that off at its prompt and back on while a
        // statement runs; one with no line editor always reads as busy, so the close asks.
        let readsWholeLines: Bool
    }

    static func isAtWork(
        _ kind: TerminalTabSession.Kind, pid: pid_t, state: (pid_t) -> State? = Self.state(of:)
    ) -> Bool {
        switch kind {
        case .sshShell:
            // What runs on the server can't be seen from here.
            return true
        case .shell:
            return state(pid)?.runsAnother ?? false
        case .client(_, _, _, let script):
            guard let now = state(pid) else { return false }
            return script != nil || now.runsAnother || now.readsWholeLines
        }
    }

    // Nil once the program has ended.
    static func state(of pid: pid_t) -> State? {
        guard pid > 0 else { return nil }
        var info = proc_bsdinfo()
        let size = Int32(MemoryLayout<proc_bsdinfo>.size)
        guard proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size else { return nil }
        return State(
            runsAnother: info.e_tpgid != 0 && info.e_tpgid != info.pbi_pgid,
            readsWholeLines: readsWholeLines(device: dev_t(bitPattern: info.e_tdev))
        )
    }

    private static func readsWholeLines(device: dev_t) -> Bool {
        var name = [CChar](repeating: 0, count: Int(MAXPATHLEN))
        guard devname_r(device, mode_t(S_IFCHR), &name, Int32(name.count)) != nil else { return true }
        let terminal = open("/dev/" + String(cString: name), O_RDONLY | O_NOCTTY | O_NONBLOCK | O_CLOEXEC)
        guard terminal >= 0 else { return true }
        defer { Darwin.close(terminal) }
        var settings = termios()
        guard tcgetattr(terminal, &settings) == 0 else { return true }
        return settings.c_lflag & tcflag_t(ICANON) != 0
    }
}
