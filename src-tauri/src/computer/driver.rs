//! Cua Driver, the separate application that reads windows and sends input. Conch downloads it
//! only when the user asks for it on the Computer use page.

use crate::inference::{Remote, fetch};
use crate::lock::Locked;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;

const APP: &str = "CuaDriver.app";
const ARCHIVE: Remote = Remote {
    name: "cua-driver.tar.gz",
    url: "https://github.com/trycua/cua/releases/download/cua-driver-rs-v0.76.3/cua-driver-rs-0.76.3-darwin-universal.tar.gz",
    sha256: "75152a94d69f0fd3577aeb0c49049e4912af0e5e59c4976cddede0938c7f6bbb",
    size: 72_938_633,
};
/// The folder in the archive that holds the application.
const FOLDER: &str = "cua-driver-rs-0.76.3-darwin-universal";
/// Its publisher's Developer ID team. macOS ties the driver's permissions to this signature.
const SIGNER: &str = "=anchor apple generic and identifier \"com.trycua.driver\" and certificate leaf[subject.OU] = \"YCK386LBJ7\"";

/// Where applications are installed: for everyone, then for the user.
fn applications() -> Vec<PathBuf> {
    let home = std::env::home_dir().map(|home| home.join("Applications"));
    [Some(PathBuf::from("/Applications")), home]
        .into_iter()
        .flatten()
        .collect()
}
fn executable(folder: &Path) -> PathBuf {
    folder.join(APP).join("Contents/MacOS/cua-driver")
}
/// The installed driver's command, whether Conch or the user installed it. An application
/// with that name from anyone else does not count.
pub fn program() -> Option<PathBuf> {
    find(&applications())
}
fn find(folders: &[PathBuf]) -> Option<PathBuf> {
    // The check takes a third of a second, so it runs once for each version of the file.
    static CHECKED: Mutex<Option<(PathBuf, SystemTime)>> = Mutex::new(None);
    folders.iter().find_map(|folder| {
        let path = executable(folder);
        let changed = path.metadata().and_then(|file| file.modified()).ok()?;
        let found = Some((path.clone(), changed));
        if *CHECKED.locked() != found {
            if !signed(&folder.join(APP)) {
                return None;
            }
            *CHECKED.locked() = found;
        }
        Some(path)
    })
}
/// A command that runs the driver without its usage reports.
pub fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.env("CUA_DRIVER_RS_TELEMETRY_ENABLED", "false");
    command
}
fn succeeds(command: &mut Command) -> bool {
    let quiet = command.stdout(Stdio::null()).stderr(Stdio::null());
    quiet.status().is_ok_and(|status| status.success())
}
fn signed(app: &Path) -> bool {
    let mut check = Command::new("/usr/bin/codesign");
    check.args([
        "--verify",
        "--deep",
        "--strict",
        "--test-requirement",
        SIGNER,
    ]);
    succeeds(check.arg(app))
}
/// Downloads the driver, checks its hash and its signature, and installs it.
pub fn install(data: &Path, progress: impl Fn(u64, u64)) -> Result<(), String> {
    let archive = fetch(data, &ARCHIVE, "Cua Driver", progress)?;
    let result = unpack(data, &archive, &applications());
    let _ = std::fs::remove_file(archive);
    result
}
/// Moves the application from `archive` into the first of `folders` that takes it.
fn unpack(data: &Path, archive: &Path, folders: &[PathBuf]) -> Result<(), String> {
    let staging = data.join("cua-driver");
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|_| "Cannot unpack Cua Driver")?;
    let result = (|| {
        let mut tar = Command::new("/usr/bin/tar");
        tar.arg("-xzf").arg(archive).arg("-C").arg(&staging);
        tar.arg(format!("{FOLDER}/{APP}"));
        if !succeeds(&mut tar) {
            return Err("Cannot unpack Cua Driver".to_string());
        }
        let app = staging.join(FOLDER).join(APP);
        if !signed(&app) {
            return Err("Cua Driver's signature is not its publisher's".into());
        }
        if folders.iter().any(|folder| folder.join(APP).exists()) {
            return Err(format!(
                "{APP} in Applications is damaged or not from its publisher. Move it to the Trash and try again"
            ));
        }
        let installed = folders.iter().any(|folder| {
            // The copy gets its name only once it is whole. `ditto` keeps the signature and
            // works between volumes.
            let copy = folder.join(format!(".{APP}.partial"));
            let _ = std::fs::remove_dir_all(&copy);
            let moved = std::fs::create_dir_all(folder).is_ok()
                && succeeds(Command::new("/usr/bin/ditto").arg(&app).arg(&copy))
                && std::fs::rename(&copy, folder.join(APP)).is_ok();
            let _ = std::fs::remove_dir_all(&copy);
            moved
        });
        if installed {
            Ok(())
        } else {
            Err("Cannot put Cua Driver in Applications".into())
        }
    })();
    let _ = std::fs::remove_dir_all(staging);
    result
}
/// Opens the driver's own guide to the two switches in System Settings.
pub fn grant() -> Result<(), String> {
    let program = program().ok_or("Cua Driver is not installed")?;
    let mut guide = command(&program);
    guide.args(["permissions", "grant"]);
    guide.stdout(Stdio::null()).stderr(Stdio::null());
    let mut guide = guide
        .spawn()
        .map_err(|_| "Cannot open the driver's guide")?;
    std::thread::spawn(move || guide.wait());
    Ok(())
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn an_archive_without_the_publishers_signature_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let app = dir.path().join(FOLDER).join(APP);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(executable(&dir.path().join(FOLDER)), "#!/bin/sh\n").unwrap();
        let archive = dir.path().join("driver.tar.gz");
        let mut tar = Command::new("/usr/bin/tar");
        tar.arg("-czf").arg(&archive).arg("-C").arg(dir.path());
        assert!(succeeds(tar.arg(FOLDER)));
        let folder = dir.path().join("Applications");
        let error = unpack(dir.path(), &archive, std::slice::from_ref(&folder)).unwrap_err();
        assert_eq!(error, "Cua Driver's signature is not its publisher's");
        assert!(!folder.join(APP).exists());
        assert!(!dir.path().join("cua-driver").exists());
        // One that is already installed does not count either.
        assert_eq!(find(&[dir.path().join(FOLDER)]), None);
    }
    #[test]
    fn a_damaged_archive_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("driver.tar.gz");
        std::fs::write(&archive, "not an archive").unwrap();
        let folder = dir.path().join("Applications");
        assert!(unpack(dir.path(), &archive, &[folder]).is_err());
    }
    #[test]
    #[ignore = "needs CONCH_CUA_ARCHIVE, the published archive"]
    fn the_published_archive_is_installed_once() {
        let dir = tempfile::tempdir().unwrap();
        let archive = PathBuf::from(std::env::var("CONCH_CUA_ARCHIVE").unwrap());
        let folder = dir.path().join("Applications");
        unpack(dir.path(), &archive, std::slice::from_ref(&folder)).unwrap();
        assert_eq!(
            find(std::slice::from_ref(&folder)),
            Some(executable(&folder))
        );
        assert!(signed(&folder.join(APP)));
        let files = std::fs::read_dir(&folder).unwrap().count();
        assert_eq!(files, 1, "the partial copy stayed");
        // One that is already there is never replaced.
        std::fs::write(executable(&folder), "changed").unwrap();
        let error = unpack(dir.path(), &archive, std::slice::from_ref(&folder)).unwrap_err();
        assert!(error.contains("Move it to the Trash"), "{error}");
        assert!(!signed(&folder.join(APP)));
    }
}
