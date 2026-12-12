//! Public Microsoft application selection, scoped to the selected game root.
//! An explicitly empty/invalid override is an error, never permission to try
//! a different application. No configuration operation accesses account files.
use super::validate_client;
use crate::error::AppResult;
use std::{ffi::OsString, fs, io::ErrorKind, path::Path};

pub const FILE: &str = "launcher_microsoft_client_id.txt";
pub const ENV: &str = "MC_LAUNCHER_CLIENT_ID";
pub const PORTAL: &str = "https://entra.microsoft.com/";
pub const FISH: &str = "set -gx MC_LAUNCHER_CLIENT_ID 'CLIENT_UUID'";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Source {
    Environment,
    Saved,
    Build,
    Missing,
}

impl Source {
    pub fn key(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::Saved => "saved",
            Self::Build => "build",
            Self::Missing => "missing",
        }
    }
}
pub struct Client {
    pub source: Source,
    pub saved: bool,
    id: Option<String>,
}
impl Client {
    pub fn load(dir: &Path) -> Self {
        Self::resolve(
            dir,
            std::env::var_os(ENV),
            option_env!("HOT_RS_MICROSOFT_CLIENT_ID"),
        )
    }
    pub(crate) fn resolve(dir: &Path, env: Option<OsString>, build: Option<&str>) -> Self {
        let path = dir.join(FILE);
        let stat = fs::symlink_metadata(&path);
        let saved = !matches!(&stat,Err(e) if e.kind()==ErrorKind::NotFound);
        let (source, value) = if let Some(raw) = env {
            (Source::Environment, raw.into_string().ok())
        } else if saved {
            let raw = stat
                .ok()
                .filter(|m| m.is_file() && m.len() <= 128)
                .and_then(|_| fs::read_to_string(path).ok());
            (Source::Saved, raw)
        } else if let Some(build) = build {
            (Source::Build, Some(build.to_owned()))
        } else {
            (Source::Missing, None)
        };
        let id = value
            .as_deref()
            .and_then(|s| validate_client(s).ok())
            .map(str::to_ascii_lowercase);
        Self { source, saved, id }
    }
    pub fn valid(&self) -> bool {
        self.id.is_some()
    }
    pub fn hint(&self) -> &'static str {
        if self.valid() {
            return "UUID format only. Confirm personal accounts, public client flows and Minecraft API approval before signing in.";
        }
        match self.source {
            Source::Environment=>"[config] Invalid MC_LAUNCHER_CLIENT_ID. Fix or unset it (Fish: set -e MC_LAUNCHER_CLIENT_ID), then restart. No fallback.",
            Source::Saved=>"[config] Saved client ID invalid or unreadable. Check permissions; use microsoft-client --reset or 5 → i to change it.",
            Source::Build=>"[config] Invalid build client ID. Set an approved UUID via microsoft-client or 5 → i.",
            Source::Missing=>"[config] No Microsoft client ID. Use 5 → i or hot-rs-launcher microsoft-client CLIENT_UUID in the same --dir. See docs/MICROSOFT.md.",
        }
    }
    /// Older credentials do not carry the binding. Once refreshed, all new
    /// credentials are scoped to the application that actually issued them.
    pub fn refresh_id(self, issued_for: Option<&str>) -> AppResult<String> {
        let id = self.into_id()?;
        if issued_for.is_some_and(|issued| !id.eq_ignore_ascii_case(issued)) {
            return Err(
                "[client] App changed. Sign in again with 5 → m or restore the previous client ID."
                    .into(),
            );
        }
        Ok(id)
    }
    pub fn into_id(self) -> AppResult<String> {
        let hint = self.hint();
        self.id.ok_or_else(|| hint.into())
    }
}
pub fn save(dir: &Path, raw: &str, replace: bool) -> AppResult<()> {
    let value = validate_client(raw)?.to_ascii_lowercase();
    let current = Client::load(dir);
    if current.source == Source::Environment {
        return Err("[config] MC_LAUNCHER_CLIENT_ID takes priority. Unset it first (Fish: set -e MC_LAUNCHER_CLIENT_ID), then restart.".into());
    }
    let path = dir.join(FILE);
    if current.saved {
        if current.id.as_deref() == Some(value.as_str()) {
            return Ok(());
        }
        if !replace {
            return Err("[config] Saved client unchanged. Use --yes to replace it. A different application needs a new sign-in.".into());
        }
        if !fs::symlink_metadata(&path)?.is_file() {
            return Err(
                "[config] Expected a regular client settings file, not a link or directory.".into(),
            );
        }
        crate::util::atomic_write(&path, value.as_bytes())?;
    } else {
        // Avoid clobbering a setting concurrently added by another launcher.
        use std::io::Write;
        fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(value.as_bytes())?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path).map_err(|e| e.error)?;
    }
    Ok(())
}
pub fn clear(dir: &Path) -> AppResult<()> {
    let path = dir.join(FILE);
    match fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => fs::remove_file(path)?,
        Ok(_) => return Err("[config] Refusing to remove a link or directory.".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    const A: &str = "10000000-0203-4531-9012-300000000012";
    const B: &str = "20000000-0203-4531-9012-300000000012";
    #[test]
    fn explicit_broken_settings_do_not_fall_through() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert_eq!(Client::resolve(root, None, None).source, Source::Missing);
        assert_eq!(Client::resolve(root, None, Some(B)).into_id().unwrap(), B);
        fs::write(root.join(FILE), A).unwrap();
        assert_eq!(Client::resolve(root, None, Some(B)).into_id().unwrap(), A);
        let env = Client::resolve(root, Some(B.into()), None);
        assert!(env.saved);
        assert_eq!(env.into_id().unwrap(), B);
        for val in ["", "   ", "not-a-uuid"] {
            assert!(Client::resolve(root, Some(val.into()), Some(B))
                .into_id()
                .is_err());
        }
        fs::write(root.join(FILE), "wrong").unwrap();
        assert!(Client::resolve(root, None, Some(B)).into_id().is_err());
        clear(root).unwrap();
        assert_eq!(Client::resolve(root, None, Some(B)).source, Source::Build);
    }
    #[test]
    fn refresh_preserves_legacy_sessions_but_rejects_cross_app_reuse() {
        let tmp = tempfile::tempdir().unwrap();
        let app = || Client::resolve(tmp.path(), None, Some(A));
        assert_eq!(app().refresh_id(None).unwrap(), A);
        assert_eq!(app().refresh_id(Some(A)).unwrap(), A);
        let error = app().refresh_id(Some(B)).unwrap_err().to_string();
        assert!(error.contains("[client]") && !error.contains(A) && !error.contains(B));
    }
    #[cfg(unix)]
    #[test]
    fn linked_client_file_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("elsewhere");
        fs::write(&path, B).unwrap();
        std::os::unix::fs::symlink(&path, dir.path().join(FILE)).unwrap();
        assert!(!Client::resolve(dir.path(), None, Some(A)).valid());
        assert!(save(dir.path(), A, true).is_err());
        assert!(clear(dir.path()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), B);
    }
}
