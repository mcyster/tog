use std::collections::HashMap;
use std::io::Write;
use std::os::fd::OwnedFd;
use std::path::Path;

use nix::errno::Errno;
use nix::fcntl::{OFlag, open};
use nix::pty::{PtyMaster, grantpt, posix_openpt, ptsname_r, unlockpt};
use nix::sys::stat::Mode;
use nix::unistd::{getpid, getsid, setsid};
use serde_json::json;

use super::{execute, tools};

const TERMINAL_HELPER_ENV: &str = "TOG_SHELL_TERMINAL_HELPER";
const TERMINAL_REPORT_PREFIX: &str = "TOG_TERMINAL_REPORT ";

#[tokio::test]
async fn a_shell_execution_is_isolated_from_the_controlling_terminal() {
    if std::env::var_os(TERMINAL_HELPER_ENV).is_some() {
        run_terminal_helper_and_exit().await;
    }

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .env(TERMINAL_HELPER_ENV, "1")
        .arg("a_shell_execution_is_isolated_from_the_controlling_terminal")
        .arg("--nocapture")
        .output()
        .expect("the terminal-isolation helper should run");
    assert!(
        output.status.success(),
        "the terminal-isolation helper failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stdout = String::from_utf8_lossy(&output.stdout);
    let report = stdout
        .lines()
        .find(|line| line.starts_with(TERMINAL_REPORT_PREFIX))
        .unwrap_or_else(|| panic!("no terminal report in helper output: {stdout}"));
    assert_terminal_report(report);
}

async fn run_terminal_helper_and_exit() -> ! {
    let controlling_terminal = acquire_controlling_terminal();
    let (parent_tty, child_tty, stdin_state) = match &controlling_terminal {
        Ok(_) => {
            let parent_tty = can_open("/dev/tty");
            let (child_tty, stdin_state) = if parent_tty {
                probe_execution_isolation().await
            } else {
                (
                    "NO_CONTROLLING_TERMINAL".to_owned(),
                    "NO_CONTROLLING_TERMINAL".to_owned(),
                )
            };
            (parent_tty, child_tty, stdin_state)
        }
        Err(message) => (false, "SETUP_FAILED".to_owned(), message.clone()),
    };
    println!(
        "{TERMINAL_REPORT_PREFIX}parent_tty={parent_tty} child_tty={child_tty} stdin={stdin_state}"
    );
    let _ = std::io::stdout().flush();
    std::process::exit(if parent_tty { 0 } else { 1 });
}

async fn probe_execution_isolation() -> (String, String) {
    let (execute_tool, _, _, _) = tools();
    let commands = "if : > /dev/tty 2>/dev/null; then printf 'TTY_ACCESSIBLE\\n'; else \
                    printf 'TTY_DENIED\\n'; fi; if read _ignored; then printf 'STDIN_OPEN\\n'; \
                    else printf 'STDIN_CLOSED\\n'; fi";
    let result = execute(&execute_tool, json!({ "commands": commands }))
        .await
        .expect("the isolation probe should run");
    let output = result["state"]["output"].as_str().unwrap_or_default();
    let child_tty = if output.contains("TTY_ACCESSIBLE") {
        "TTY_ACCESSIBLE"
    } else {
        "TTY_DENIED"
    };
    let stdin_state = if output.contains("STDIN_OPEN") {
        "STDIN_OPEN"
    } else {
        "STDIN_CLOSED"
    };
    (child_tty.to_owned(), stdin_state.to_owned())
}

struct ControllingTerminal {
    _master: PtyMaster,
    _slave: OwnedFd,
}

fn acquire_controlling_terminal() -> Result<ControllingTerminal, String> {
    match setsid() {
        Ok(_) => {}
        Err(Errno::EPERM) => {
            if getsid(None) != Ok(getpid()) {
                return Err("the process could not become a session leader".to_owned());
            }
        }
        Err(error) => return Err(format!("could not create a session: {error}")),
    }

    let master = posix_openpt(OFlag::O_RDWR)
        .map_err(|error| format!("could not open a PTY master: {error}"))?;
    grantpt(&master).map_err(|error| format!("could not grant the PTY: {error}"))?;
    unlockpt(&master).map_err(|error| format!("could not unlock the PTY: {error}"))?;
    let slave_name =
        ptsname_r(&master).map_err(|error| format!("could not name the PTY slave: {error}"))?;
    let slave = open(Path::new(&slave_name), OFlag::O_RDWR, Mode::empty())
        .map_err(|error| format!("could not open the PTY slave: {error}"))?;
    Ok(ControllingTerminal {
        _master: master,
        _slave: slave,
    })
}

fn can_open(path: &str) -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path)
        .is_ok()
}

fn assert_terminal_report(report: &str) {
    let fields: HashMap<&str, &str> = report
        .split_whitespace()
        .skip(1)
        .filter_map(|field| field.split_once('='))
        .collect();
    assert_eq!(
        fields.get("parent_tty").copied(),
        Some("true"),
        "the helper process must have a controlling terminal; report: {report}"
    );
    assert_eq!(
        fields.get("child_tty").copied(),
        Some("TTY_DENIED"),
        "a spawned command must not access the controlling terminal; report: {report}"
    );
    assert_eq!(
        fields.get("stdin").copied(),
        Some("STDIN_CLOSED"),
        "standard input must stay disconnected; report: {report}"
    );
}
