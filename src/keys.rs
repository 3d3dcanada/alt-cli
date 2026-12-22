//! API keys: the environment first, then a private file Alt keeps on request.
//!
//! Connections store only a variable *name*. A key typed into Alt goes to
//! `keys.toml` in the data folder, readable by this account only, and is never
//! logged, exported, backed up or shown again. It is not encrypted: like `gh`,
//! `aws` and SSH private keys without a passphrase, the file permission is the
//! protection.
use crate::config::{atomic_write, private_dir};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::RwLock,
};

pub const FILE: &str = "keys.toml";
static ROOT: RwLock<Option<PathBuf>> = RwLock::new(None);

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default)]
    keys: BTreeMap<String, String>,
}

/// Name the data folder whose saved keys this process may use.
pub fn open(root: &Path) {
    *ROOT.write().expect("key store") = Some(root.to_owned());
}

pub fn valid_name(name: &str) -> bool {
    name.len() <= 100
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn read(root: &Path) -> Result<Saved> {
    let path = root.join(FILE);
    match std::fs::read_to_string(&path) {
        // The error must not quote the file: it holds keys.
        Ok(text) => {
            toml::from_str(&text).map_err(|_| anyhow::anyhow!("{} is damaged", path.display()))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(error) => Err(error).with_context(|| format!("Cannot read {}", path.display())),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Environment,
    Saved,
    Missing,
}
impl Place {
    pub fn label(self) -> &'static str {
        match self {
            Self::Environment => "key in your environment",
            Self::Saved => "key saved in Alt",
            Self::Missing => "no key yet",
        }
    }
}
fn environment(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}
/// Whether Alt itself keeps this key, so that it is there without your shell too.
pub fn saved(root: &Path, name: &str) -> bool {
    read(root).is_ok_and(|s| s.keys.contains_key(name))
}
pub fn place(root: &Path, name: &str) -> Place {
    if environment(name).is_some() {
        Place::Environment
    } else if saved(root, name) {
        Place::Saved
    } else {
        Place::Missing
    }
}

pub fn get(name: &str) -> Result<String> {
    if let Some(value) = environment(name) {
        return Ok(value);
    }
    let root = ROOT.read().expect("key store").clone();
    if let Some(root) = root
        && let Some(value) = read(&root)?.keys.remove(name)
    {
        return Ok(value);
    }
    anyhow::bail!(
        "No API key for {name}. Paste it on Sources, run `alt keys set {name}`, or export {name} before starting Alt"
    )
}

pub fn set(root: &Path, name: &str, value: &str) -> Result<()> {
    ensure!(
        valid_name(name),
        "Name the key like NVIDIA_API_KEY: letters, digits and underscores"
    );
    let value = value.trim();
    ensure!(!value.is_empty(), "The key is empty");
    ensure!(
        value.len() <= 8192 && value.chars().all(|c| c.is_ascii_graphic()),
        "That does not look like an API key: it has spaces or unusual characters"
    );
    private_dir(root)?;
    let mut saved = read(root)?;
    saved.keys.insert(name.into(), value.into());
    write(root, &saved)
}
pub fn remove(root: &Path, name: &str) -> Result<bool> {
    let mut saved = read(root)?;
    let found = saved.keys.remove(name).is_some();
    if found {
        write(root, &saved)?;
    }
    Ok(found)
}
fn write(root: &Path, saved: &Saved) -> Result<()> {
    let path = root.join(FILE);
    atomic_write(&path, toml::to_string(saved)?.as_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}
/// Names only; values are never listed.
pub fn names(root: &Path) -> Vec<String> {
    read(root)
        .map(|s| s.keys.into_keys().collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn saved_keys_are_private_named_and_removable() {
        let dir = tempfile::tempdir().unwrap();
        set(dir.path(), "ALT_TEST_VAULT_KEY", " sk-abc \n").unwrap();
        assert_eq!(names(dir.path()), ["ALT_TEST_VAULT_KEY"]);
        assert_eq!(place(dir.path(), "ALT_TEST_VAULT_KEY"), Place::Saved);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(FILE)).unwrap();
            assert_eq!(mode.permissions().mode() & 0o777, 0o600);
        }
        open(dir.path());
        assert_eq!(get("ALT_TEST_VAULT_KEY").unwrap(), "sk-abc");
        assert!(set(dir.path(), "bad name", "x").is_err());
        assert!(set(dir.path(), "A", "two words").is_err());
        assert!(remove(dir.path(), "ALT_TEST_VAULT_KEY").unwrap());
        let missing = get("ALT_TEST_VAULT_KEY").unwrap_err().to_string();
        assert!(missing.contains("alt keys set"), "{missing}");
        std::fs::write(dir.path().join(FILE), "keys = \"sk-secret").unwrap();
        let damaged = get("ALT_TEST_VAULT_KEY").unwrap_err().to_string();
        assert!(!damaged.contains("sk-secret"), "{damaged}");
    }
}
