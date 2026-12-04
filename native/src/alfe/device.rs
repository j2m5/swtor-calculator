//! An application-scoped proof; raw machine identifiers and secrets stay local.
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const UNAVAILABLE: &str = "Alfe device proof unavailable.";
const DOMAIN: &[u8] = b"swtor-calculator/alfe/device-proof/v1\0";

pub(super) fn token() -> Result<String, String> {
    let path = swtor_core::saves::BuildStore::default_path()
        .map_err(|_| UNAVAILABLE.to_owned())?
        .with_file_name("alfe-device-secret-v1");
    let machine = machine_id().map_err(|_| UNAVAILABLE.to_owned())?;
    token_at(&path, &machine)
}

fn token_at(path: &Path, machine: &str) -> Result<String, String> {
    if machine.is_empty() {
        return Err(UNAVAILABLE.to_owned());
    }
    let secret = load_or_create_secret(path).map_err(|_| UNAVAILABLE.to_owned())?;
    let mut digest = Sha256::new();
    digest.update(DOMAIN);
    digest.update(secret);
    digest.update(machine.as_bytes());
    Ok(format!("{:x}", digest.finalize()))
}

fn read_secret(path: &Path) -> std::io::Result<[u8; 32]> {
    let file = fs::File::open(path)?;
    let mut bytes = Vec::with_capacity(33);
    file.take(33).read_to_end(&mut bytes)?;
    bytes
        .try_into()
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidData))
}

fn load_or_create_secret(path: &Path) -> std::io::Result<[u8; 32]> {
    match read_secret(path) {
        Ok(secret) => return Ok(secret),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    let mut secret = [0; 32];
    getrandom::getrandom(&mut secret)
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::Other))?;
    temporary.write_all(&secret)?;
    temporary.as_file().sync_all()?;
    // Publish only a complete file. A concurrent winner is always read back.
    match temporary.persist_noclobber(path) {
        Ok(_) => {}
        Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.error),
    }
    read_secret(path)
}

fn normalize_machine_id(value: &str) -> Result<String, ()> {
    let value = value.trim();
    let compact: String = value.chars().filter(|c| *c != '-').collect();
    if compact.len() != 32
        || !compact.bytes().all(|c| c.is_ascii_hexdigit())
        || compact.bytes().all(|c| c == b'0')
    {
        return Err(());
    }
    Ok(compact.to_ascii_lowercase())
}

#[cfg(target_os = "windows")]
fn machine_id() -> Result<String, ()> {
    use std::{os::windows::process::CommandExt, process::Command};
    let executable = std::env::var_os("SystemRoot").ok_or(())?;
    let output = Command::new(Path::new(&executable).join("System32/reg.exe"))
        .args([
            "query",
            r"HKLM\SOFTWARE\Microsoft\Cryptography",
            "/v",
            "MachineGuid",
            "/reg:64",
        ])
        .creation_flags(0x08000000) // CREATE_NO_WINDOW
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| ())?;
    let value = text
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            if fields.next()? != "MachineGuid" || fields.next()? != "REG_SZ" {
                return None;
            }
            fields.next()
        })
        .ok_or(())?;
    normalize_machine_id(value)
}

#[cfg(target_os = "linux")]
fn machine_id() -> Result<String, ()> {
    for path in ["/etc/machine-id", "/var/lib/dbus/machine-id"] {
        if let Ok(value) = fs::read_to_string(path) {
            if let Ok(value) = normalize_machine_id(&value) {
                return Ok(value);
            }
        }
    }
    Err(())
}

#[cfg(target_os = "macos")]
fn machine_id() -> Result<String, ()> {
    let output = std::process::Command::new("/usr/sbin/ioreg")
        .args(["-rd1", "-c", "IOPlatformExpertDevice"])
        .output()
        .map_err(|_| ())?;
    if !output.status.success() {
        return Err(());
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| ())?;
    let value = text
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once('=')?;
            (key.trim() == "\"IOPlatformUUID\"").then(|| value.trim().trim_matches('"'))
        })
        .ok_or(())?;
    normalize_machine_id(value)
}

#[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
fn machine_id() -> Result<String, ()> {
    Err(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_survives_restart_reinstall_and_profile_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        let first = token_at(&path, "machine-a").unwrap();
        // The application installation and build/profile contents are not inputs.
        std::fs::write(directory.path().join("builds.sqlite3"), b"new profile").unwrap();
        assert_eq!(first, token_at(&path, "machine-a").unwrap());
        assert_eq!(first.len(), 64);
        assert!(first
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)));
    }

    #[test]
    fn copied_secret_on_another_machine_has_different_proof() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        assert_ne!(
            token_at(&path, "machine-a").unwrap(),
            token_at(&path, "machine-b").unwrap()
        );
    }

    #[test]
    fn different_user_secrets_have_different_proofs() {
        let directory = tempfile::tempdir().unwrap();
        assert_ne!(
            token_at(&directory.path().join("a"), "machine-a").unwrap(),
            token_at(&directory.path().join("b"), "machine-a").unwrap()
        );
    }

    #[test]
    fn corrupt_seed_is_preserved_and_returns_neutral_error() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        std::fs::write(&path, b"partial").unwrap();
        assert_eq!(
            token_at(&path, "machine-a").unwrap_err(),
            "Alfe device proof unavailable."
        );
        assert_eq!(std::fs::read(path).unwrap(), b"partial");
    }

    #[test]
    fn abandoned_temporary_seed_does_not_poison_creation() {
        use std::io::Write;
        let directory = tempfile::tempdir().unwrap();
        let mut abandoned = tempfile::NamedTempFile::new_in(directory.path()).unwrap();
        abandoned.write_all(b"partial").unwrap();
        let path = directory.path().join("device-secret");
        let first = token_at(&path, "machine-a").unwrap();
        assert_eq!(first, token_at(&path, "machine-a").unwrap());
        assert_eq!(std::fs::read(path).unwrap().len(), 32);
    }

    #[test]
    fn concurrent_first_use_reads_one_complete_secret() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(12));
        let handles: Vec<_> = (0..12)
            .map(|_| {
                let path = path.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    barrier.wait();
                    token_at(&path, "machine-a").unwrap()
                })
            })
            .collect();
        let proofs: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(proofs.iter().all(|proof| proof == &proofs[0]));
        assert_eq!(std::fs::read(path).unwrap().len(), 32);
    }

    #[test]
    fn existing_seed_read_error_does_not_replace_it() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        std::fs::create_dir(&path).unwrap();
        assert!(token_at(&path, "machine-a").is_err());
        assert!(path.is_dir());
    }

    #[cfg(unix)]
    #[test]
    fn secret_is_only_readable_by_owner() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("device-secret");
        token_at(&path, "machine-a").unwrap();
        assert_eq!(
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
