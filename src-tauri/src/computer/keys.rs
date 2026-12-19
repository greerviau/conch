//! Keys of other services. They come from the environment of the user's shell, and Conch never
//! saves them.

use crate::lock::Locked;
use std::collections::HashMap;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const NAMES: [&str; 2] = ["HERMES_API_KEY", "JEV_API_KEY"];
const MARK: &str = "::conch::";

/// The keys that Conch was started with.
static OWN: OnceLock<HashMap<&str, String>> = OnceLock::new();
/// What the shell said, once it was asked.
static SHELL: Mutex<Option<HashMap<&str, String>>> = Mutex::new(None);

/// Takes the keys out of the environment, so no program that Conch starts gets them. Call it
/// before the first thread starts.
pub fn take() {
    let mut own = HashMap::new();
    for name in NAMES {
        if let Ok(key) = std::env::var(name) {
            // No other thread can read the environment yet.
            unsafe { std::env::remove_var(name) }
            own.insert(name, key);
        }
    }
    let _ = OWN.set(own);
}
/// The key with this name. An application started from the desktop does not get what the user's
/// shell sets, so the shell is asked too, which can take seconds.
pub fn find(name: &str) -> Option<String> {
    look(name, true)
}
/// Like `find`, but a shell that did not have the key is not asked again.
pub fn known(name: &str) -> Option<String> {
    look(name, false)
}
fn look(name: &str, again: bool) -> Option<String> {
    let own = OWN.get().and_then(|own| own.get(name));
    if let Some(key) = own.filter(|key| !key.is_empty()) {
        return Some(key.clone());
    }
    let mut shell = SHELL.locked();
    let found = shell.as_ref().and_then(|keys| keys.get(name)).cloned();
    if found.is_some() || shell.is_some() && !again {
        return found;
    }
    let program = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let keys = shell_keys(&program, Duration::from_secs(5));
    shell.insert(keys).get(name).cloned()
}
/// The keys that an interactive login shell has.
fn shell_keys(shell: &str, patience: Duration) -> HashMap<&'static str, String> {
    let values: String = NAMES.map(|name| format!(" \"${name}\"")).concat();
    let Ok(mut child) = Command::new(shell)
        .args([
            "-ilc",
            &format!("printf '{MARK}%s'{values}; printf '{MARK}'"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return HashMap::new();
    };
    let (send, read) = channel();
    if let Some(mut output) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = output.read_to_string(&mut text);
            let _ = send.send(text);
        });
    }
    let text = read.recv_timeout(patience).unwrap_or_default();
    let _ = child.kill();
    let _ = child.wait();
    // The startup files of a shell can print too.
    let values = text
        .split(MARK)
        .skip(1)
        .map(|value| value.trim().to_string());
    let keys = NAMES.into_iter().zip(values);
    keys.filter(|(_, value)| !value.is_empty()).collect()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn the_keys_are_read_from_the_shell_whatever_else_the_shell_prints() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let shell = dir.path().join("shell");
        let install = |body: &str| {
            std::fs::write(&shell, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
            shell.to_str().unwrap().to_string()
        };
        let second = Duration::from_secs(1);
        let unset = "unset HERMES_API_KEY JEV_API_KEY";
        let noisy = install(&format!(
            "echo welcome\n{unset}\nJEV_API_KEY=abc\neval \"$2\""
        ));
        assert_eq!(
            shell_keys(&noisy, second),
            [("JEV_API_KEY", "abc".into())].into()
        );
        let both = install("HERMES_API_KEY=h\nJEV_API_KEY=j\neval \"$2\"");
        assert_eq!(shell_keys(&both, second)["HERMES_API_KEY"], "h");
        let none = install(&format!("{unset}\neval \"$2\""));
        assert!(shell_keys(&none, second).is_empty());
        let stuck = install("exec sleep 60");
        let start = Instant::now();
        assert!(shell_keys(&stuck, Duration::from_millis(200)).is_empty());
        assert!(start.elapsed() < Duration::from_secs(20));
        assert!(shell_keys("/no/such/shell", second).is_empty());
    }
    #[test]
    fn no_program_that_conch_starts_inherits_a_key() {
        const NAME: &str = "computer::keys::tests::no_program_that_conch_starts_inherits_a_key";
        if std::env::var("CONCH_CHILD").is_ok() {
            take();
            for name in NAMES {
                assert!(std::env::var_os(name).is_none());
                assert_eq!(find(name).as_deref(), Some("abc"));
            }
            return;
        }
        // Another process, because the environment belongs to every test of this one.
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", NAME])
            .env("CONCH_CHILD", "1")
            .envs(NAMES.map(|name| (name, "abc")))
            .output()
            .unwrap();
        assert!(child.status.success(), "{child:?}");
    }
}
