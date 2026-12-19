//! Auto-update through GitHub Releases.
//!
//! The repository is taken from the `OXIDE_REPO` environment variable at build time
//! (GitHub Actions sets it to "owner/repo"). Local builds without it have updates disabled.

use self_update::backends::github::{ReleaseList, Update};

const REPO: Option<&str> = option_env!("OXIDE_REPO");
const CURRENT: &str = env!("CARGO_PKG_VERSION");

fn repo() -> Option<(&'static str, &'static str)> {
    REPO.and_then(|r| r.split_once('/'))
}

/// Newest published version if it is greater than the running one.
pub fn latest_version() -> Option<String> {
    let (owner, name) = repo()?;
    let releases = ReleaseList::configure()
        .repo_owner(owner)
        .repo_name(name)
        .build()
        .ok()?
        .fetch()
        .ok()?;
    releases
        .into_iter()
        .map(|r| r.version)
        .find(|v| self_update::version::bump_is_greater(CURRENT, v).unwrap_or(false))
}

/// Downloads the newest release and replaces the running executable.
/// Returns the new version; the caller should restart the app.
pub fn apply() -> Result<String, String> {
    let (owner, name) = repo().ok_or_else(|| "обновления выключены в этой сборке".to_string())?;
    let status = Update::configure()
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

pub fn no_update_message() -> String {
    if repo().is_some() {
        format!("У вас последняя версия ({CURRENT})")
    } else {
        "Обновления выключены в этой сборке".to_string()
    }
}
