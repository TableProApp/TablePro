// A shell on another machine, which the test plays: what the terminal reads, types, resizes and closes.

use tablepro_test_support::FarShell;

use super::*;

fn far_shell() -> (SessionConfig, FarShell) {
    let (channel, shell) = FarShell::new();
    (SessionConfig::new(SessionCommand::Remote(channel), SIZE), shell)
}

#[test]
fn a_shell_on_another_machine_is_drawn_typed_to_and_resized_as_one_here() {
    let (config, shell) = far_shell();
    let mut probe = Probe::start(config);
    shell.print("far away\r\n");
    assert!(probe.shows("far away"), "{}", probe.screen());

    assert!(probe.session.write_text("ls\r"));
    assert_eq!(shell.typed(WAIT).unwrap(), b"ls\r");
    probe.session.resize(TermSize { cols: 132, ..SIZE }).unwrap();

    // The first is the size the terminal had as the session took the shell.
    let sizes: Vec<_> = shell.sizes().iter().map(|size| (size.cols, size.rows)).collect();
    assert_eq!(sizes, [(80, 24), (132, 24)]);
    assert_eq!(probe.session.pid(), None);
    assert!(probe.session.program().is_none());

    shell.print("bye\r\n");
    shell.end(Some(7), None);
    assert_eq!(
        probe.exited(),
        Some(SessionEvent::Exited {
            code: Some(7),
            signal: None
        })
    );
    assert!(probe.screen().contains("bye"), "{}", probe.screen());
    probe.assert_nothing_after_exit();
}

// file://localhost and a server that shares this machine's name both name a folder that can exist here too.
#[test]
fn a_shell_on_another_machine_names_no_folder_of_this_one() {
    let here = tempfile::tempdir().unwrap();
    let (config, shell) = far_shell();
    let mut probe = Probe::start(config);
    let path = here.path().to_string_lossy().replace('\\', "/");
    shell.print(&format!(
        "\x1b]7;file://localhost/{}\x07there",
        path.trim_start_matches('/')
    ));
    assert!(probe.shows("there"), "{}", probe.screen());

    assert!(
        !probe.session.working_directory().is_empty(),
        "the shell reported no folder"
    );
    assert_eq!(probe.session.local_working_directory(), None);
}

#[test]
fn closing_the_session_or_refusing_its_launch_ends_the_shell() {
    let (config, shell) = far_shell();
    let mut probe = Probe::start(config);
    probe.session.close();
    assert!(probe.exited().is_some());
    assert!(shell.is_closed());

    let (mut config, shell) = far_shell();
    config.guard_launch(|| Err(LaunchRefused));
    let refused = Session::spawn(config, Arc::new(|| {}));
    assert_eq!(refused.err(), Some(SessionError::LaunchRefused));
    assert!(shell.is_closed());
    assert!(shell.sizes().is_empty(), "a refused launch still resized the shell");
}

#[test]
fn what_the_owner_holds_for_the_shell_goes_at_its_exit() {
    struct Held(Arc<AtomicUsize>);
    impl Drop for Held {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicUsize::new(0));
    let (mut config, shell) = far_shell();
    config.hold_until_exit(Held(dropped.clone()));
    let mut probe = Probe::start(config);
    shell.print("up");
    assert!(probe.shows("up"));
    assert_eq!(dropped.load(Ordering::SeqCst), 0);

    shell.end(Some(0), None);

    assert!(probe.exited().is_some());
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}
