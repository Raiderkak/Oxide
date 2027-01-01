//! Auto-update through GitHub Releases.
//!
//! The repository is taken from the `OXIDE_REPO` environment variable at build time
//! (GitHub Actions sets it to "owner/repo"). Local builds without it have updates disabled.

use self_update::backends::github::{ReleaseList, Update};

const REPO: Option<&str> = option_env!("OXIDE_REPO");
const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn repo() -> Result<(&'static str, &'static str), String> {
    REPO.and_then(|r| r.split_once('/'))
        .ok_or_else(|| "обновления выключены в этой сборке".to_string())
}

pub fn current() -> &'static str {
    CURRENT
}

/// Ok(Some(version)) if a newer release exists, Ok(None) if up to date, Err(reason) if the check failed.
pub fn check() -> Result<Option<String>, String> {
    let (owner, name) = repo()?;
    let releases = ReleaseList::configure()
        .repo_owner(owner)
        .repo_name(name)
        .build()
        .map_err(|e| e.to_string())?
        .fetch()
        .map_err(|e| e.to_string())?;
    Ok(releases
        .into_iter()
        .map(|r| r.version)
        .find(|v| self_update::version::bump_is_greater(CURRENT, v).unwrap_or(false)))
}

/// Downloads the newest release and replaces the running executable.
/// Returns the new version; the new file takes effect after a restart.
pub fn apply() -> Result<String, String> {
    let (owner, name) = repo()?;
    let mut update = Update::configure();
    #[cfg(signed_updates)]
    update.verifying_keys([*include_bytes!("../assets/update.pub")]);
    let status = update
        .repo_owner(owner)
        .repo_name(name)
        .bin_name("oxide")
        .show_download_progress(false)
        .show_output(false)
        .no_confirm(true)
        .current_version(CURRENT)
        .build()
        .map_err(|e| e.to_string())?
        .update()
        .map_err(|e| e.to_string())?;
    Ok(status.version().to_string())
}
