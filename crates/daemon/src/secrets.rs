//! Secrets (spec D24, #5, #64): the system keyring, with an owner-only file fallback that warns. Items:
//! `service=singularity account=<name>` (`soloist`, `spotify`).
//!
//! - Linux: Secret Service via `secret-tool` (KWallet, GNOME Keyring, KeePassXC…)
//! - macOS: the login Keychain via `/usr/bin/security`. Items it creates trust that (Apple-signed) tool, so a rebuilt
//!   `singularityd` reads them without a Keychain prompt. Values go over stdin (`security -i`, hex), never on a
//!   command line.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Where a secret ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stored {
    Keyring,
    /// the keyring wasn't available: an owner-only file (0600) instead
    File(PathBuf),
}

/// What this OS calls its keyring, for messages (the Host's word).
pub use singularity_config::host::KEYRING;

fn fallback_dir() -> PathBuf {
    singularity_config::app_folders::AppFolders::this().config.join("secrets")
}

/// `SINGULARITY_NO_KEYRING=1` skips the keyring (tests, or a deliberate file-only setup).
fn keyring() -> bool {
    std::env::var_os("SINGULARITY_NO_KEYRING").is_none()
}

/// Is the keyring in use? (Then its client tool is one the health check names when missing.)
pub fn keyring_enabled() -> bool {
    keyring()
}

/// The keyring's copy of a secret, if there is one.
pub fn in_keyring(account: &str) -> Option<String> {
    let o = keyring().then(|| store::lookup(account)?.stderr(Stdio::null()).output().ok()).flatten()?;
    let v = String::from_utf8_lossy(&o.stdout).trim().to_string();
    (o.status.success() && !v.is_empty()).then_some(v)
}

/// Read a secret: keyring first, then the fallback file.
pub fn get(account: &str) -> Option<String> {
    if let Some(v) = in_keyring(account) {
        return Some(v);
    }
    let v = std::fs::read_to_string(fallback_dir().join(account)).ok()?.trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Store a secret in the keyring, or (if there is none) in an owner-only file.
pub fn set(account: &str, value: &str) -> std::io::Result<Stored> {
    let stored = || keyring() && store::store(account, value) && in_keyring(account).as_deref() == Some(value);
    store_in(stored, &fallback_dir().join(account), value, || forget_keyring(account))
}

/// [`set`], given whether the keyring took it and how to take the keyring's copy away: a value that goes to the file
/// takes an older keyring copy with it, or `get` (keyring first) would keep answering with that one (#147).
fn store_in(stored: impl FnOnce() -> bool, file: &std::path::Path, value: &str, forget: impl FnOnce()) -> std::io::Result<Stored> {
    if stored() {
        let _ = std::fs::remove_file(file);
        return Ok(Stored::Keyring);
    }
    write_private(file, value)?;
    forget();
    Ok(Stored::File(file.to_path_buf()))
}

/// Take a secret out of the keyring (nothing if the keyring isn't in use).
fn forget_keyring(account: &str) {
    if keyring() && let Some(mut c) = store::remove(account) {
        let _ = c.stdout(Stdio::null()).stderr(Stdio::null()).status();
    }
}

/// Remove a secret everywhere.
pub fn clear(account: &str) {
    forget_keyring(account);
    let _ = std::fs::remove_file(fallback_dir().join(account));
}

/// Run `cmd` with `input` on its stdin; true if it took it and succeeded.
fn feed(mut cmd: Command, input: &str) -> bool {
    let Ok(mut c) = cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let wrote = c.stdin.take().map(|mut s| s.write_all(input.as_bytes()).is_ok()).unwrap_or(false);
    wrote && c.wait().is_ok_and(|s| s.success())
}

#[cfg(not(target_os = "macos"))]
mod store {
    use std::process::Command;

    pub fn lookup(account: &str) -> Option<Command> {
        let mut c = crate::programs::command(crate::programs::Tool::SecretTool.find()?);
        c.args(["lookup", "service", "singularity", "account", account]);
        Some(c)
    }

    /// The value goes over stdin, never on a command line.
    pub fn store(account: &str, value: &str) -> bool {
        let Some(mut c) = crate::programs::Tool::SecretTool.find().map(crate::programs::command) else { return false };
        c.args(["store", "--label", &format!("Singularity: {account}"), "service", "singularity", "account", account]);
        super::feed(c, value)
    }

    pub fn remove(account: &str) -> Option<Command> {
        let mut c = crate::programs::command(crate::programs::Tool::SecretTool.find()?);
        c.args(["clear", "service", "singularity", "account", account]);
        Some(c)
    }
}

#[cfg(target_os = "macos")]
mod store {
    use std::process::Command;

    const SECURITY: &str = "/usr/bin/security";

    pub fn lookup(account: &str) -> Option<Command> {
        let mut c = crate::programs::command(SECURITY);
        c.args(["find-generic-password", "-s", "singularity", "-a", account, "-w"]);
        Some(c)
    }

    /// `security -i` reads the command from stdin, the value hex-encoded (`-X`): never on a command line, no quoting.
    /// `-U` replaces an existing item.
    pub fn store(account: &str, value: &str) -> bool {
        if !account.chars().all(|c| c.is_ascii_alphanumeric()) {
            return false;
        }
        let hex: String = value.bytes().map(|b| format!("{b:02x}")).collect();
        let line = format!("add-generic-password -U -s singularity -a {account} -l \"Singularity: {account}\" -X {hex}\n");
        let mut c = crate::programs::command(SECURITY);
        c.arg("-i");
        super::feed(c, &line)
    }

    pub fn remove(account: &str) -> Option<Command> {
        let mut c = crate::programs::command(SECURITY);
        c.args(["delete-generic-password", "-s", "singularity", "-a", account]);
        Some(c)
    }
}

/// Write `value` to `path`, readable by its owner only (directory 0700, file 0600).
///
/// `mode(0600)` only applies when the file is created: a loose file from an older build (or a copied backup) keeps its
/// mode. Tightening the open handle also closes the window between creating a file and chmod'ing it by path.
pub fn write_private(path: &std::path::Path, value: &str) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(path)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(value.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_files_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s/secret");
        write_private(&p, "x").unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::metadata(p.parent().unwrap()).unwrap().permissions().mode() & 0o777, 0o700);
    }

    /// #147: a secret that couldn't go into the keyring goes to the file, and the keyring's older copy goes, since `get`
    /// reads the keyring first and would keep answering with it.
    #[test]
    fn a_secret_that_falls_back_to_the_file_takes_the_keyring_copy_away() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s/spotify");
        let mut forgot = 0;
        assert_eq!(store_in(|| false, &p, "new", || forgot += 1).unwrap(), Stored::File(p.clone()));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(forgot, 1, "the keyring's old copy is taken away");
        // into the keyring: the file goes, the keyring keeps it
        assert_eq!(store_in(|| true, &p, "newer", || forgot += 1).unwrap(), Stored::Keyring);
        assert!(!p.exists());
        assert_eq!(forgot, 1);
        // the file can't be written either: the keyring's copy stays (it's all there is)
        std::fs::write(dir.path().join("blocked"), "").unwrap();
        assert!(store_in(|| false, &dir.path().join("blocked/spotify"), "x", || forgot += 1).is_err());
        assert_eq!(forgot, 1);
    }

    /// S9: an existing loose file (an older build's, a copied backup) is tightened, not left readable.
    #[test]
    fn an_existing_loose_file_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s/secret");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "old").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&p, "new").unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "new");
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
