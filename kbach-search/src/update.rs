//! Updates come from this repository's GitHub Releases. A check reads the release list and offers
//! the newest stable `vX.Y.Z` release when it is newer than this build and carries exactly the
//! Windows x64 installer and `SHA256SUMS` the release workflow uploads (docs/releases.md).
//! Updating downloads that installer, checks it against its `SHA256SUMS` line, and starts it in
//! update mode: setup waits for the app to quit, updates the same folder and starts the app again.

use anyhow::{bail, ensure, Context, Result};
use kbach_core::model_download::{self, PinnedFile};
use serde::Deserialize;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;

const REPO: &str = "Caivy/kbach-search";
const MAX_INSTALLER_BYTES: u64 = 1 << 30;
const MAX_SUMS_BYTES: u64 = 64 << 10;
const MAX_LIST_BYTES: u64 = 4 << 20;
const CURL_STATUS_TRAILER_BYTES: u64 = 4;

/// A stable `MAJOR.MINOR.PATCH` version. Ordering compares the numbers, so 0.10.0 is newer than 0.9.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReleaseVersion {
    major: u32,
    minor: u32,
    patch: u32,
}

impl ReleaseVersion {
    /// Three decimal numbers without leading zeros, and nothing else: no prerelease or build suffix.
    pub fn parse(text: &str) -> Option<Self> {
        let number = |part: &str| -> Option<u32> {
            let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
            if digits && (part == "0" || !part.starts_with('0')) {
                part.parse().ok()
            } else {
                None
            }
        };
        let parts: Vec<&str> = text.split('.').collect();
        let [major, minor, patch] = parts.as_slice() else {
            return None;
        };
        Some(Self {
            major: number(major)?,
            minor: number(minor)?,
            patch: number(patch)?,
        })
    }

    /// A release tag: `v` and the version.
    pub fn from_tag(tag: &str) -> Option<Self> {
        Self::parse(tag.strip_prefix('v')?)
    }

    /// This build's version.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("the workspace version is MAJOR.MINOR.PATCH")
    }
}

impl fmt::Display for ReleaseVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// A release download, at the one URL this repository's release for its version serves it from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asset {
    name: String,
    url: String,
    size: u64,
}

/// A newer release that passed every check in [`newest_release`]; nothing else makes one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRelease {
    version: ReleaseVersion,
    page: String,
    installer: Asset,
    checksums: Asset,
}

impl UpdateRelease {
    pub fn version(&self) -> ReleaseVersion {
        self.version
    }

    /// The release's GitHub page, with its notes and downloads.
    pub fn page(&self) -> &str {
        &self.page
    }

    pub fn installer_size(&self) -> u64 {
        self.installer.size
    }
}

fn installer_name(version: ReleaseVersion) -> String {
    format!("kbach-search-{version}-windows-x64-setup.exe")
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    state: String,
}

/// The update `releases_json` (GitHub's release list) offers a build of version `current`: the
/// numerically newest published stable release, if it is newer. A newest release without exactly
/// the expected downloads is an error, never a reason to offer an older one.
pub fn newest_release(
    releases_json: &str,
    current: ReleaseVersion,
) -> Result<Option<UpdateRelease>> {
    let releases: Vec<GitHubRelease> =
        serde_json::from_str(releases_json).context("GitHub sent an unreadable release list")?;
    let newest = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Some((ReleaseVersion::from_tag(&r.tag_name)?, r)))
        .max_by_key(|(version, _)| *version);
    let Some((version, release)) = newest.filter(|(version, _)| *version > current) else {
        return Ok(None);
    };
    let asset = |name: &str, max_size: u64| -> Result<Asset> {
        let mut named = release.assets.iter().filter(|a| a.name == name);
        let (Some(asset), None) = (named.next(), named.next()) else {
            bail!("release {version} does not have exactly one {name}");
        };
        let url = format!("https://github.com/{REPO}/releases/download/v{version}/{name}");
        ensure!(
            asset.browser_download_url == url,
            "release {version} links {name} from elsewhere"
        );
        ensure!(
            asset.state == "uploaded",
            "release {version} is still uploading {name}"
        );
        ensure!(
            (1..=max_size).contains(&asset.size),
            "release {version} has a {name} of {} bytes",
            asset.size
        );
        Ok(Asset {
            name: name.into(),
            url,
            size: asset.size,
        })
    };
    Ok(Some(UpdateRelease {
        version,
        page: format!("https://github.com/{REPO}/releases/tag/v{version}"),
        installer: asset(&installer_name(version), MAX_INSTALLER_BYTES)?,
        checksums: asset("SHA256SUMS", MAX_SUMS_BYTES)?,
    }))
}

/// The SHA-256 that `sums`, written by `sha256sum`, lists for `name` on its one line.
pub fn checksum_for(sums: &str, name: &str) -> Result<String> {
    let mut hashes = sums.lines().filter_map(|line| {
        let line = line.trim_end_matches('\r');
        let (hash, file) = line.split_once("  ").or_else(|| line.split_once(" *"))?;
        (file == name).then_some(hash)
    });
    let (Some(hash), None) = (hashes.next(), hashes.next()) else {
        bail!("SHA256SUMS does not list {name} exactly once");
    };
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "SHA256SUMS has a malformed hash for {name}"
    );
    Ok(hash.to_ascii_lowercase())
}

/// Asks GitHub for this repository's releases and picks the update for a build of `current`.
pub fn check(current: ReleaseVersion) -> Result<Option<UpdateRelease>> {
    check_at(
        &format!("https://api.github.com/repos/{REPO}/releases?per_page=10"),
        current,
    )
}

fn check_at(url: &str, current: ReleaseVersion) -> Result<Option<UpdateRelease>> {
    // Unauthenticated: GitHub allows 60 API requests an hour per IP address, and the app ships no token.
    let headers = [
        "Accept: application/vnd.github+json",
        "X-GitHub-Api-Version: 2022-11-28",
    ];
    let (status, body) = get(url, &headers, MAX_LIST_BYTES)?;
    match status {
        200 => newest_release(
            std::str::from_utf8(&body).context("GitHub sent an unreadable release list")?,
            current,
        ),
        403 | 429 => bail!("GitHub limits how often this network can check; try again later"),
        status => bail!("GitHub answered HTTP {status}"),
    }
}

/// A GET through curl.exe, as the model download does: the response status and at most `max_bytes`
/// of body, within 30 seconds. Redirects, such as GitHub's to its download servers, stay on HTTPS.
fn get(url: &str, headers: &[&str], max_bytes: u64) -> Result<(u16, Vec<u8>)> {
    let mut command = model_download::curl_command();
    command
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--proto-redir",
            "=https",
        ])
        .args([
            "--connect-timeout",
            "10",
            "--max-time",
            "30",
            "--max-filesize",
        ])
        .arg(max_bytes.to_string())
        .args([
            "--user-agent",
            concat!("kbach-search/", env!("CARGO_PKG_VERSION")),
        ])
        // curl expands the `\n`, so the status is the last line after the body.
        .args(["--write-out", "\\n%{response_code}"]);
    for header in headers {
        command.args(["--header", header]);
    }
    let mut child = command
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("start curl.exe")?;
    // A body without a length is cut off here: the body, a newline, and three digits.
    let limit = max_bytes + CURL_STATUS_TRAILER_BYTES;
    let mut out = Vec::new();
    if let Some(stdout) = child.stdout.take() {
        stdout.take(limit + 1).read_to_end(&mut out)?;
    }
    if out.len() as u64 > limit {
        let _ = child.kill();
        let _ = child.wait();
        bail!("the response from {url} is larger than expected");
    }
    let output = child.wait_with_output()?;
    if !output.status.success() {
        // 6 no DNS, 7 no connection, 28 timed out, 35 TLS handshake, 56 connection dropped.
        if let Some(6 | 7 | 28 | 35 | 56) = output.status.code() {
            bail!("Could not reach GitHub. Check the internet connection");
        }
        if output.status.code() == Some(63) {
            bail!("the response from {url} is larger than expected");
        }
        let error = String::from_utf8_lossy(&output.stderr);
        bail!(
            "{}",
            error
                .trim()
                .lines()
                .last()
                .unwrap_or("curl exited with an error")
        );
    }
    let split = out
        .iter()
        .rposition(|&b| b == b'\n')
        .context("curl wrote no status")?;
    let status = std::str::from_utf8(&out[split + 1..])
        .ok()
        .and_then(|code| code.parse().ok())
        .context("curl wrote no status")?;
    out.truncate(split);
    Ok((status, out))
}

/// An installer whose bytes matched its release's `SHA256SUMS` line; only [`download`] makes one,
/// so setup never starts from anything else.
#[derive(Debug)]
pub struct Installer {
    path: PathBuf,
}

impl Installer {
    fn verify(path: PathBuf, sha256: &str) -> Result<Self> {
        let actual = model_download::sha256_file(&path)?;
        ensure!(
            actual == sha256,
            "the downloaded installer failed its checksum"
        );
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Starts setup silently in update mode for the copy installed in `dir`. Setup waits for this
    /// app to quit before it replaces any file, then starts the updated app; the caller quits next.
    #[cfg(windows)]
    pub fn start(&self, dir: &Path) -> Result<std::process::Child> {
        use std::os::windows::process::CommandExt;
        // NSIS reads `/D=` only as the last argument, unquoted, taking the rest of the command line
        // as the folder, spaces included. `arg` would quote a folder with a space in its name.
        let mut folder = std::ffi::OsString::from("/D=");
        folder.push(dir);
        std::process::Command::new(&self.path)
            .args(["/S", "/UPDATE"])
            .raw_arg(folder)
            .spawn()
            .context("start Setup")
    }
}

/// Downloads `release`'s installer into `dir`, keeping no other file there, and checks it against
/// the release's `SHA256SUMS`. `progress(done, total)` counts installer bytes. A partial download
/// resumes on the next attempt.
pub fn download(
    release: &UpdateRelease,
    dir: &Path,
    cancel: &AtomicBool,
    progress: impl FnMut(u64, u64),
) -> Result<Installer> {
    let (status, sums) = get(&release.checksums.url, &[], release.checksums.size)?;
    ensure!(
        status == 200,
        "GitHub answered HTTP {status} for SHA256SUMS"
    );
    let sha256 = checksum_for(&String::from_utf8_lossy(&sums), &release.installer.name)?;
    let file = PinnedFile {
        name: release.installer.name.clone(),
        url: release.installer.url.clone(),
        sha256,
        size: release.installer.size,
    };
    let part = format!("{}.part", file.name);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        if name != file.name.as_str() && name != part.as_str() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    model_download::download(dir, std::slice::from_ref(&file), cancel, progress)?;
    let path = dir.join(&file.name);
    Installer::verify(path.clone(), &file.sha256).inspect_err(|_| {
        let _ = std::fs::remove_file(&path);
    })
}

/// Where the update stands. The UI thread owns the one value and changes it only through
/// [`UpdateState::apply`], which also says what work to start.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking {
        manual: bool,
    },
    UpToDate,
    InstallFailed {
        code: u32,
    },
    Available(UpdateRelease),
    Downloading {
        release: UpdateRelease,
        done: u64,
    },
    /// Setup passed its checksum and is running; the app quits so it can replace the files.
    Installing(UpdateRelease),
    Failed {
        error: String,
        /// The release a failed download was for; `None` when the check failed.
        release: Option<UpdateRelease>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateEvent {
    /// The check after startup (`manual: false`) or "Check for updates".
    Check {
        manual: bool,
    },
    Checked(Result<Option<UpdateRelease>, String>),
    /// "Update and restart" or "Try again" after a failed download.
    Install,
    /// Bytes of the installer downloaded so far.
    Progress(u64),
    /// The installer downloaded, passed its checksum and setup started; or one of those failed.
    Started(Result<(), String>),
}

/// The work a transition asks the shell to start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateWork {
    Nothing,
    Check,
    /// Download, verify and start setup for this release, reporting `Progress` and `Started`.
    Download(UpdateRelease),
    /// Setup is waiting for the app to quit.
    Quit,
}

impl UpdateState {
    /// Moves to the state `event` leads to. An event that does not fit the state, such as a second
    /// click while a download runs or progress from a download that already failed, changes nothing.
    pub fn apply(&mut self, event: UpdateEvent) -> UpdateWork {
        use UpdateState::*;
        let (next, work) = match (std::mem::take(self), event) {
            (
                Idle | UpToDate | InstallFailed { .. } | Failed { release: None, .. },
                UpdateEvent::Check { manual },
            ) => (Checking { manual }, UpdateWork::Check),
            (Checking { manual }, UpdateEvent::Checked(result)) => {
                let next = match result {
                    Ok(None) => UpToDate,
                    Ok(Some(release)) => Available(release),
                    Err(error) if manual => Failed {
                        error,
                        release: None,
                    },
                    // The check after startup fails quietly, offline or not.
                    Err(_) => Idle,
                };
                (next, UpdateWork::Nothing)
            }
            (
                Available(release)
                | Failed {
                    release: Some(release),
                    ..
                },
                UpdateEvent::Install,
            ) => (
                Downloading {
                    release: release.clone(),
                    done: 0,
                },
                UpdateWork::Download(release),
            ),
            (Downloading { release, .. }, UpdateEvent::Progress(done)) => {
                (Downloading { release, done }, UpdateWork::Nothing)
            }
            (Downloading { release, .. }, UpdateEvent::Started(Ok(()))) => {
                (Installing(release), UpdateWork::Quit)
            }
            (Downloading { release, .. }, UpdateEvent::Started(Err(error))) => (
                Failed {
                    error,
                    release: Some(release),
                },
                UpdateWork::Nothing,
            ),
            (state, _) => (state, UpdateWork::Nothing),
        };
        *self = next;
        work
    }

    /// The release the state is about, if any.
    pub fn release(&self) -> Option<&UpdateRelease> {
        match self {
            UpdateState::Available(release)
            | UpdateState::Downloading { release, .. }
            | UpdateState::Installing(release)
            | UpdateState::Failed {
                release: Some(release),
                ..
            } => Some(release),
            _ => None,
        }
    }
}

/// How this copy of the app was installed, which decides how it updates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installation {
    /// Setup installed this copy in `dir`, as registered for uninstall, and can update it there.
    Installed { dir: PathBuf },
    /// A portable or development copy. Setup would install a second copy, so it links the release page instead.
    Portable,
}

/// Setup's registered install folder decides: a copy running from anywhere else is portable.
pub fn installation(exe: &Path, registered: Option<PathBuf>) -> Installation {
    let Some(dir) = registered else {
        return Installation::Portable;
    };
    // Canonical paths settle case, a trailing separator, short names and links.
    let canonical = |path: &Path| std::fs::canonicalize(path).ok();
    match (exe.parent().and_then(canonical), canonical(&dir)) {
        (Some(running), Some(installed)) if running == installed => Installation::Installed { dir },
        _ => Installation::Portable,
    }
}

/// What the button next to the update line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateAction {
    None,
    Check,
    Install,
    OpenPage,
}

/// The About page's update line and button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateView {
    pub text: String,
    pub button: &'static str,
    pub action: UpdateAction,
    /// Shows a "What's new" link to the release page next to the button.
    pub notes: bool,
}

pub fn view(state: &UpdateState, installation: &Installation) -> UpdateView {
    let shown = |text: String, button, action| UpdateView {
        text,
        button,
        action,
        notes: false,
    };
    let offer = |text: String, button| {
        match installation {
        Installation::Installed { .. } => UpdateView {
            text,
            button,
            action: UpdateAction::Install,
            notes: true,
        },
        Installation::Portable => shown(
            format!("{text} This copy was not installed with Setup, so download the new version from its release page."),
            "Open release page",
            UpdateAction::OpenPage,
        ),
    }
    };
    match state {
        UpdateState::Idle => shown(
            "Kbach Search checks GitHub for a new version when it starts.".into(),
            "Check for updates",
            UpdateAction::Check,
        ),
        UpdateState::Checking { .. } => shown(
            "Checking GitHub for a new version...".into(),
            "",
            UpdateAction::None,
        ),
        UpdateState::UpToDate => shown(
            "You have the latest version.".into(),
            "Check again",
            UpdateAction::Check,
        ),
        UpdateState::InstallFailed { code } => shown(
            match code {
                5 => "Setup could not close the running app or replace its executable. Your existing version is running. Try the update again.",
                6 => "Setup could not install the required Microsoft Visual C++ runtime. Download the installer from GitHub and approve the Windows permission prompt.",
                _ => "Setup could not finish the update. Check for updates to retry or download the installer from GitHub.",
            }.into(),
            "Check for updates",
            UpdateAction::Check,
        ),
        UpdateState::Available(release) => offer(
            format!("Version {} is available.", release.version),
            "Update and restart",
        ),
        UpdateState::Downloading { release, done } => shown(
            format!(
                "Downloading version {}: {} of {} MB",
                release.version,
                crate::meaning::megabytes(*done),
                crate::meaning::megabytes(release.installer.size)
            ),
            "",
            UpdateAction::None,
        ),
        UpdateState::Installing(_) => shown(
            "Starting Setup. Kbach Search restarts when the update is installed.".into(),
            "",
            UpdateAction::None,
        ),
        UpdateState::Failed {
            error,
            release: Some(release),
        } => offer(
            format!("Could not update to {}: {error}", release.version),
            "Try again",
        ),
        UpdateState::Failed {
            error,
            release: None,
        } => shown(
            format!("Could not check for updates: {error}"),
            "Try again",
            UpdateAction::Check,
        ),
    }
}

/// The launcher footer's update button, empty when there is nothing to show.
pub fn launcher_note(state: &UpdateState) -> String {
    match state {
        UpdateState::Available(release)
        | UpdateState::Failed {
            release: Some(release),
            ..
        } => format!("Version {} available", release.version),
        UpdateState::Downloading { .. } => "Downloading update".into(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> ReleaseVersion {
        ReleaseVersion::parse(text).unwrap()
    }

    #[test]
    fn versions_compare_by_number() {
        assert!(v("0.10.0") > v("0.9.0"));
        assert!(v("1.0.0") > v("0.99.99"));
        assert!(v("0.1.10") > v("0.1.9"));
        assert_eq!(v("2.3.4").to_string(), "2.3.4");
        assert_eq!(ReleaseVersion::from_tag("v0.2.0"), Some(v("0.2.0")));
    }

    #[test]
    fn only_stable_three_part_versions_parse() {
        for bad in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "01.2.3",
            "1.02.3",
            "1.2.03",
            "1.2.3-beta.1",
            "1.2.3+build",
            "-1.2.3",
            "+1.2.3",
            "1.2.x",
            " 1.2.3",
            "1..3",
            "99999999999.0.0",
        ] {
            assert_eq!(ReleaseVersion::parse(bad), None, "{bad:?}");
        }
        for bad_tag in ["0.2.0", "V0.2.0", "release-0.2.0", "v0.2.0-rc.1", "vv0.2.0"] {
            assert_eq!(ReleaseVersion::from_tag(bad_tag), None, "{bad_tag:?}");
        }
    }

    const SETUP_020: &str = "kbach-search-0.2.0-windows-x64-setup.exe";

    fn asset(tag: &str, name: &str, size: u64) -> serde_json::Value {
        serde_json::json!({
            "name": name,
            "state": "uploaded",
            "size": size,
            "browser_download_url": format!("https://github.com/Caivy/kbach-search/releases/download/{tag}/{name}"),
        })
    }

    /// A release as the GitHub release list shows it, with the downloads the release workflow uploads.
    fn release(tag: &str) -> serde_json::Value {
        let version = tag.trim_start_matches('v');
        serde_json::json!({
            "tag_name": tag,
            "draft": false,
            "prerelease": false,
            "html_url": format!("https://github.com/Caivy/kbach-search/releases/tag/{tag}"),
            "assets": [
                asset(tag, &format!("kbach-search-{version}-windows-x64-setup.exe"), 40_000_000),
                asset(tag, &format!("kbach-search-{version}-windows-x64.zip"), 50_000_000),
                asset(tag, "SHA256SUMS", 200),
            ],
        })
    }

    fn newest(releases: &[serde_json::Value]) -> Result<Option<UpdateRelease>> {
        newest_release(
            &serde_json::Value::from(releases.to_vec()).to_string(),
            v("0.1.0"),
        )
    }

    #[test]
    fn a_newer_release_is_offered_with_its_exact_downloads() {
        let update = newest(&[release("v0.2.0"), release("v0.1.0")])
            .unwrap()
            .unwrap();
        assert_eq!(update.version(), v("0.2.0"));
        assert_eq!(
            update.page(),
            "https://github.com/Caivy/kbach-search/releases/tag/v0.2.0"
        );
        assert_eq!(update.installer_size(), 40_000_000);
        assert_eq!(
            update.installer.url,
            format!("https://github.com/Caivy/kbach-search/releases/download/v0.2.0/{SETUP_020}")
        );
        assert_eq!(
            update.checksums.url,
            "https://github.com/Caivy/kbach-search/releases/download/v0.2.0/SHA256SUMS"
        );
    }

    #[test]
    fn the_numerically_newest_release_wins_whatever_the_list_order() {
        let update = newest(&[release("v0.9.0"), release("v0.10.0"), release("v0.2.0")]).unwrap();
        assert_eq!(update.unwrap().version(), v("0.10.0"));
    }

    #[test]
    fn the_current_or_an_older_release_offers_nothing() {
        assert_eq!(newest(&[release("v0.1.0")]).unwrap(), None);
        assert_eq!(newest(&[release("v0.0.9")]).unwrap(), None);
        assert_eq!(newest(&[]).unwrap(), None);
    }

    #[test]
    fn drafts_prereleases_and_unstable_tags_are_skipped() {
        let mut draft = release("v0.3.0");
        draft["draft"] = true.into();
        let mut prerelease = release("v0.4.0");
        prerelease["prerelease"] = true.into();
        let odd = [
            release("v0.5.0-rc.1"),
            release("nightly"),
            release("0.6.0"),
            release("v07.0.0"),
        ];
        let mut all = vec![draft, prerelease, release("v0.2.0")];
        all.extend(odd.clone());
        assert_eq!(newest(&all).unwrap().unwrap().version(), v("0.2.0"));
        let mut skipped = odd.to_vec();
        skipped.push(release("v0.1.0"));
        assert_eq!(newest(&skipped).unwrap(), None);
    }

    #[test]
    fn a_newest_release_without_exactly_the_expected_downloads_is_refused() {
        let mut missing_installer = release("v0.2.0");
        missing_installer["assets"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        let mut wrong_platform = release("v0.2.0");
        wrong_platform["assets"][0] = asset(
            "v0.2.0",
            "kbach-search-0.2.0-windows-arm64-setup.exe",
            40_000_000,
        );
        let mut missing_sums = release("v0.2.0");
        missing_sums["assets"].as_array_mut().unwrap().remove(2);
        let mut duplicate = release("v0.2.0");
        duplicate["assets"]
            .as_array_mut()
            .unwrap()
            .push(asset("v0.2.0", SETUP_020, 41_000_000));
        let mut other_repo = release("v0.2.0");
        other_repo["assets"][0]["browser_download_url"] =
            format!("https://github.com/someone/kbach-search/releases/download/v0.2.0/{SETUP_020}")
                .into();
        let mut other_tag = release("v0.2.0");
        other_tag["assets"][0]["browser_download_url"] =
            format!("https://github.com/Caivy/kbach-search/releases/download/v0.1.0/{SETUP_020}")
                .into();
        let mut plain_http = release("v0.2.0");
        plain_http["assets"][2]["browser_download_url"] =
            "http://github.com/Caivy/kbach-search/releases/download/v0.2.0/SHA256SUMS".into();
        let mut uploading = release("v0.2.0");
        uploading["assets"][0]["state"] = "starter".into();
        let mut empty = release("v0.2.0");
        empty["assets"][0]["size"] = 0.into();
        let mut huge_sums = release("v0.2.0");
        huge_sums["assets"][2]["size"] = (10u64 << 20).into();
        for (what, broken) in [
            ("missing installer", missing_installer),
            ("wrong platform", wrong_platform),
            ("missing SHA256SUMS", missing_sums),
            ("duplicate installer", duplicate),
            ("another repository", other_repo),
            ("another tag", other_tag),
            ("plain http", plain_http),
            ("still uploading", uploading),
            ("empty installer", empty),
            ("oversized SHA256SUMS", huge_sums),
        ] {
            assert!(newest(&[broken, release("v0.1.5")]).is_err(), "{what}");
        }
    }

    #[test]
    fn malformed_release_lists_are_errors() {
        assert!(newest_release("{\"message\": \"Not Found\"}", v("0.1.0")).is_err());
        assert!(newest_release("not json", v("0.1.0")).is_err());
        let mut no_flags = release("v0.2.0");
        no_flags.as_object_mut().unwrap().remove("draft");
        assert!(newest(&[no_flags]).is_err());
    }

    const SETUP_HASH: &str = "3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b";
    const SUMS: &str = "\
3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b  kbach-search-0.2.0-windows-x64-setup.exe
9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08  kbach-search-0.2.0-windows-x64.zip
";

    #[test]
    fn the_checksum_comes_from_the_installers_own_line() {
        assert_eq!(checksum_for(SUMS, SETUP_020).unwrap(), SETUP_HASH);
        let binary_mode = format!("{SETUP_HASH} *{SETUP_020}\n");
        assert_eq!(checksum_for(&binary_mode, SETUP_020).unwrap(), SETUP_HASH);
        let upper_crlf = format!("{}  {SETUP_020}\r\n", SETUP_HASH.to_uppercase());
        assert_eq!(checksum_for(&upper_crlf, SETUP_020).unwrap(), SETUP_HASH);
    }

    #[test]
    fn a_missing_duplicate_or_malformed_checksum_line_is_refused() {
        let other_names = SUMS.replace(SETUP_020, "kbach-search-0.2.0-windows-x64-setup.exe.old");
        let twice = format!("{SUMS}{}", SUMS.lines().next().unwrap());
        let short = SUMS.replace("3a7bd3e2", "3a7bd3");
        let not_hex = SUMS.replace("3a7bd3e2", "3a7bd3zz");
        let one_space = SUMS.replace(
            "  kbach-search-0.2.0-windows-x64-setup",
            " kbach-search-0.2.0-windows-x64-setup",
        );
        for (what, sums) in [
            ("no line", other_names.as_str()),
            ("two lines", &twice),
            ("short hash", &short),
            ("not hex", &not_hex),
            ("one space", &one_space),
            ("empty", ""),
        ] {
            assert!(checksum_for(sums, SETUP_020).is_err(), "{what}");
        }
    }

    fn update_020() -> UpdateRelease {
        newest(&[release("v0.2.0")]).unwrap().unwrap()
    }

    fn installed() -> Installation {
        Installation::Installed {
            dir: "C:\\Users\\me\\AppData\\Local\\Programs\\Kbach Search".into(),
        }
    }

    /// Applies `events` from `Idle` and returns the state and the work each event asked for.
    fn run(events: Vec<UpdateEvent>) -> (UpdateState, Vec<UpdateWork>) {
        let mut state = UpdateState::default();
        let work = events.into_iter().map(|e| state.apply(e)).collect();
        (state, work)
    }

    #[test]
    fn the_startup_check_offers_a_newer_release_to_an_installed_copy() {
        let (state, work) = run(vec![
            UpdateEvent::Check { manual: false },
            UpdateEvent::Checked(Ok(Some(update_020()))),
        ]);
        assert_eq!(work, [UpdateWork::Check, UpdateWork::Nothing]);
        let shown = view(&state, &installed());
        assert_eq!(shown.text, "Version 0.2.0 is available.");
        assert_eq!(
            (shown.button, shown.action, shown.notes),
            ("Update and restart", UpdateAction::Install, true)
        );
        assert_eq!(launcher_note(&state), "Version 0.2.0 available");
    }

    #[test]
    fn a_portable_copy_links_the_release_page_instead_of_installing() {
        let (state, _) = run(vec![
            UpdateEvent::Check { manual: true },
            UpdateEvent::Checked(Ok(Some(update_020()))),
        ]);
        let shown = view(&state, &Installation::Portable);
        assert!(
            shown.text.starts_with("Version 0.2.0 is available. "),
            "{}",
            shown.text
        );
        assert!(
            shown.text.contains("not installed with Setup"),
            "{}",
            shown.text
        );
        assert_eq!(
            (shown.button, shown.action, shown.notes),
            ("Open release page", UpdateAction::OpenPage, false)
        );
        assert_eq!(
            state.release().map(|r| r.page()),
            Some("https://github.com/Caivy/kbach-search/releases/tag/v0.2.0")
        );
    }

    #[test]
    fn a_failed_startup_check_stays_silent_but_a_manual_one_explains() {
        let offline = || UpdateEvent::Checked(Err("Could not reach GitHub".into()));
        let (quiet, _) = run(vec![UpdateEvent::Check { manual: false }, offline()]);
        assert_eq!(quiet, UpdateState::Idle);
        assert_eq!(launcher_note(&quiet), "");

        let (failed, _) = run(vec![UpdateEvent::Check { manual: true }, offline()]);
        let shown = view(&failed, &installed());
        assert_eq!(
            shown.text,
            "Could not check for updates: Could not reach GitHub"
        );
        assert_eq!(
            (shown.button, shown.action),
            ("Try again", UpdateAction::Check)
        );
        let (_, work) = run(vec![
            UpdateEvent::Check { manual: true },
            offline(),
            UpdateEvent::Check { manual: true },
        ]);
        assert_eq!(work.last(), Some(&UpdateWork::Check));
    }

    #[test]
    fn no_newer_release_reads_as_up_to_date() {
        let (state, _) = run(vec![
            UpdateEvent::Check { manual: true },
            UpdateEvent::Checked(Ok(None)),
        ]);
        let shown = view(&state, &installed());
        assert_eq!(shown.text, "You have the latest version.");
        assert_eq!(
            (shown.button, shown.action),
            ("Check again", UpdateAction::Check)
        );
    }

    #[test]
    fn repeated_clicks_start_one_check_and_one_download() {
        let (_, work) = run(vec![
            UpdateEvent::Check { manual: true },
            UpdateEvent::Check { manual: true },
            UpdateEvent::Checked(Ok(Some(update_020()))),
            UpdateEvent::Install,
            UpdateEvent::Install,
            UpdateEvent::Check { manual: true },
        ]);
        assert_eq!(
            work,
            [
                UpdateWork::Check,
                UpdateWork::Nothing,
                UpdateWork::Nothing,
                UpdateWork::Download(update_020()),
                UpdateWork::Nothing,
                UpdateWork::Nothing,
            ]
        );
    }

    #[test]
    fn the_download_shows_progress_then_hands_over_to_setup() {
        let total = update_020().installer_size();
        let (state, work) = run(vec![
            UpdateEvent::Check { manual: false },
            UpdateEvent::Checked(Ok(Some(update_020()))),
            UpdateEvent::Install,
            UpdateEvent::Progress(12 << 20),
        ]);
        assert_eq!(
            state,
            UpdateState::Downloading {
                release: update_020(),
                done: 12 << 20
            }
        );
        assert_eq!(work.last(), Some(&UpdateWork::Nothing));
        let shown = view(&state, &installed());
        assert_eq!(
            shown.text,
            format!(
                "Downloading version 0.2.0: 12 of {} MB",
                crate::meaning::megabytes(total)
            )
        );
        assert_eq!(shown.action, UpdateAction::None);
        assert_eq!(launcher_note(&state), "Downloading update");

        let mut state = state;
        assert_eq!(state.apply(UpdateEvent::Started(Ok(()))), UpdateWork::Quit);
        let shown = view(&state, &installed());
        assert_eq!(
            shown.text,
            "Starting Setup. Kbach Search restarts when the update is installed."
        );
        assert_eq!(shown.action, UpdateAction::None);
    }

    #[test]
    fn a_failed_download_can_be_retried() {
        let (mut state, _) = run(vec![
            UpdateEvent::Check { manual: false },
            UpdateEvent::Checked(Ok(Some(update_020()))),
            UpdateEvent::Install,
            UpdateEvent::Started(Err("the installer failed its checksum".into())),
        ]);
        let shown = view(&state, &installed());
        assert_eq!(
            shown.text,
            "Could not update to 0.2.0: the installer failed its checksum"
        );
        assert_eq!(
            (shown.button, shown.action, shown.notes),
            ("Try again", UpdateAction::Install, true)
        );
        assert_eq!(launcher_note(&state), "Version 0.2.0 available");
        assert_eq!(state.apply(UpdateEvent::Progress(5)), UpdateWork::Nothing);
        assert!(matches!(state, UpdateState::Failed { .. }));
        assert_eq!(
            state.apply(UpdateEvent::Install),
            UpdateWork::Download(update_020())
        );
        assert_eq!(
            state,
            UpdateState::Downloading {
                release: update_020(),
                done: 0
            }
        );
    }

    #[test]
    fn a_failed_setup_explains_the_problem_and_allows_a_new_check() {
        for (code, explanation) in [
            (
                5,
                "could not close the running app or replace its executable",
            ),
            (6, "Microsoft Visual C++ runtime"),
            (2, "could not finish the update"),
        ] {
            let mut state = UpdateState::InstallFailed { code };
            let shown = view(&state, &installed());
            assert!(shown.text.contains(explanation));
            assert_eq!(shown.action, UpdateAction::Check);
            assert_eq!(shown.button, "Check for updates");
            assert_eq!(
                state.apply(UpdateEvent::Check { manual: true }),
                UpdateWork::Check
            );
            assert_eq!(state, UpdateState::Checking { manual: true });
        }
    }

    #[test]
    fn only_a_copy_in_setups_registered_folder_counts_as_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("Kbach Search");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("kbach-search.exe");
        std::fs::write(&exe, b"").unwrap();
        assert_eq!(
            installation(&exe, Some(dir.clone())),
            Installation::Installed { dir: dir.clone() }
        );
        #[cfg(windows)]
        {
            let spelled =
                std::path::PathBuf::from(format!("{}\\", dir.display().to_string().to_uppercase()));
            assert_eq!(
                installation(&exe, Some(spelled.clone())),
                Installation::Installed { dir: spelled }
            );
        }
        let elsewhere = tmp.path().join("portable");
        std::fs::create_dir_all(&elsewhere).unwrap();
        assert_eq!(
            installation(&elsewhere.join("kbach-search.exe"), Some(dir.clone())),
            Installation::Portable
        );
        assert_eq!(installation(&exe, None), Installation::Portable);
        assert_eq!(
            installation(&exe, Some(tmp.path().join("missing"))),
            Installation::Portable
        );
    }

    /// Serves `routes` (path, status, body) over HTTP on localhost for the rest of the test run.
    fn serve(routes: Vec<(String, u16, Vec<u8>)>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut request = String::new();
                let _ = reader.read_line(&mut request);
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or_default();
                let (status, body) = routes
                    .iter()
                    .find(|(route, ..)| route == path)
                    .map(|(_, status, body)| (*status, body.as_slice()))
                    .unwrap_or((404, b"".as_slice()));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(body);
            }
        });
        base
    }

    fn sha256(bytes: &[u8]) -> String {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), bytes).unwrap();
        kbach_core::model_download::sha256_file(file.path()).unwrap()
    }

    /// Release 0.2.0 served from `base`, as `newest_release` would have checked it.
    fn served_release(base: &str, installer: &[u8], sums: &str) -> UpdateRelease {
        UpdateRelease {
            version: v("0.2.0"),
            page: format!("{base}/page"),
            installer: Asset {
                name: SETUP_020.into(),
                url: format!("{base}/{SETUP_020}"),
                size: installer.len() as u64,
            },
            checksums: Asset {
                name: "SHA256SUMS".into(),
                url: format!("{base}/SHA256SUMS"),
                size: sums.len() as u64,
            },
        }
    }

    fn serve_release(installer: &[u8], sums: &str) -> UpdateRelease {
        let base = serve(vec![
            (format!("/{SETUP_020}"), 200, installer.to_vec()),
            ("/SHA256SUMS".into(), 200, sums.as_bytes().to_vec()),
        ]);
        served_release(&base, installer, sums)
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    #[test]
    fn the_downloaded_installer_matches_its_checksum_line() {
        let installer: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let sums = format!(
            "{}  {SETUP_020}\n{}  kbach-search-0.2.0-windows-x64.zip\n",
            sha256(&installer),
            "0".repeat(64)
        );
        let release = serve_release(&installer, &sums);
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("updates");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("kbach-search-0.1.5-windows-x64-setup.exe"),
            b"an older update",
        )
        .unwrap();
        let mut last = (0, 0);
        let verified = download(&release, &dir, &AtomicBool::new(false), |done, total| {
            last = (done, total)
        })
        .unwrap();
        assert_eq!(std::fs::read(verified.path()).unwrap(), installer);
        assert_eq!(last, (300_000, 300_000));
        assert_eq!(files_in(&dir), [SETUP_020]);
    }

    #[test]
    fn a_checksum_mismatch_leaves_no_installer_to_start() {
        let installer = b"setup bytes".to_vec();
        let sums = format!("{}  {SETUP_020}\n", sha256(b"other bytes"));
        let tmp = tempfile::tempdir().unwrap();
        let error = download(
            &serve_release(&installer, &sums),
            tmp.path(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap_err();
        assert!(error.to_string().contains("checksum"), "{error:#}");
        assert!(
            files_in(tmp.path()).is_empty(),
            "{:?}",
            files_in(tmp.path())
        );
    }

    #[test]
    fn an_installer_already_on_disk_is_checked_again() {
        let installer = b"setup bytes".to_vec();
        let sums = format!("{}  {SETUP_020}\n", sha256(&installer));
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join(SETUP_020), b"SETUP BYTES").unwrap();
        let error = download(
            &serve_release(&installer, &sums),
            tmp.path(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap_err();
        assert!(error.to_string().contains("checksum"), "{error:#}");
        assert!(files_in(tmp.path()).is_empty());
        download(
            &serve_release(&installer, &sums),
            tmp.path(),
            &AtomicBool::new(false),
            |_, _| {},
        )
        .unwrap();
    }

    #[test]
    fn sha256sums_without_the_installer_stops_before_downloading_it() {
        let sums = format!("{}  kbach-search-0.2.0-windows-x64.zip\n", "0".repeat(64));
        let tmp = tempfile::tempdir().unwrap();
        assert!(download(
            &serve_release(b"setup", &sums),
            tmp.path(),
            &AtomicBool::new(false),
            |_, _| {}
        )
        .is_err());
        assert!(files_in(tmp.path()).is_empty());
    }

    #[test]
    fn sha256sums_larger_than_github_listed_is_refused() {
        let installer = b"setup bytes".to_vec();
        let sums = format!("{}  {SETUP_020}\n", sha256(&installer));
        let base = serve(vec![
            (format!("/{SETUP_020}"), 200, installer.clone()),
            (
                "/SHA256SUMS".into(),
                200,
                format!("{sums}{}", "x".repeat(10_000)).into_bytes(),
            ),
        ]);
        let tmp = tempfile::tempdir().unwrap();
        let release = served_release(&base, &installer, &sums);
        assert!(download(&release, tmp.path(), &AtomicBool::new(false), |_, _| {}).is_err());
        assert!(files_in(tmp.path()).is_empty());
    }

    #[test]
    fn the_check_reads_githubs_answer() {
        let list = serde_json::Value::from(vec![release("v0.2.0")]).to_string();
        let base = serve(vec![
            ("/list".into(), 200, list.into_bytes()),
            ("/empty".into(), 200, b"[]".to_vec()),
            (
                "/limited".into(),
                403,
                b"{\"message\": \"API rate limit exceeded\"}".to_vec(),
            ),
            ("/busy".into(), 503, b"".to_vec()),
        ]);
        let found = check_at(&format!("{base}/list"), v("0.1.0"))
            .unwrap()
            .unwrap();
        assert_eq!(found.version(), v("0.2.0"));
        assert_eq!(
            check_at(&format!("{base}/empty"), v("0.1.0")).unwrap(),
            None
        );
        let limited = check_at(&format!("{base}/limited"), v("0.1.0")).unwrap_err();
        assert!(
            limited.to_string().contains("try again later"),
            "{limited:#}"
        );
        let busy = check_at(&format!("{base}/busy"), v("0.1.0")).unwrap_err();
        assert!(busy.to_string().contains("503"), "{busy:#}");
    }

    #[test]
    fn an_unreachable_server_reads_as_offline() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let error = check_at(&format!("http://127.0.0.1:{port}/list"), v("0.1.0")).unwrap_err();
        assert!(
            error.to_string().starts_with("Could not reach GitHub"),
            "{error:#}"
        );
    }
}

/// The handoff to setup, run by `scripts/windows/verify-update-handoff.ps1` against an isolated
/// build of setup (its own name, uninstall key and instance mutex), never against a real install.
#[cfg(all(test, windows))]
mod handoff {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::CreateMutexW;

    struct Setup {
        installer: Installer,
        dir: PathBuf,
        mutex: String,
    }

    fn setup() -> Setup {
        let var = |name| {
            std::env::var_os(name).unwrap_or_else(|| {
                panic!("{name} is unset; run scripts/windows/verify-update-handoff.ps1")
            })
        };
        let path = PathBuf::from(var("KBACH_HANDOFF_SETUP"));
        let sha256 = model_download::sha256_file(&path).unwrap();
        Setup {
            installer: Installer::verify(path, &sha256).unwrap(),
            dir: var("KBACH_HANDOFF_DIR").into(),
            mutex: var("KBACH_HANDOFF_MUTEX").to_string_lossy().into_owned(),
        }
    }

    struct RunningApp(HANDLE);

    impl RunningApp {
        fn start(name: &str) -> Self {
            Self(unsafe { CreateMutexW(None, false, &windows::core::HSTRING::from(name)) }.unwrap())
        }
    }

    impl Drop for RunningApp {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
        let mut files: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read(e.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    }

    fn wait(mut child: std::process::Child, limit: Duration) -> std::process::ExitStatus {
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                return status;
            }
            if start.elapsed() > limit {
                let _ = child.kill();
                panic!("setup still running after {limit:?}");
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    #[ignore = "scripts/windows/verify-update-handoff.ps1 runs it"]
    fn setup_waits_for_the_app_to_quit_then_updates_its_folder() {
        let setup = setup();
        let app = RunningApp::start(&setup.mutex);
        let before = files(&setup.dir);
        let child = setup.installer.start(&setup.dir).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(
            files(&setup.dir),
            before,
            "setup changed files while the app ran"
        );
        drop(app);
        assert_eq!(wait(child, Duration::from_secs(60)).code(), Some(0));
    }

    #[test]
    #[ignore = "scripts/windows/verify-update-handoff.ps1 runs it"]
    fn setup_gives_up_without_changing_files_while_the_app_keeps_running() {
        let setup = setup();
        let _app = RunningApp::start(&setup.mutex);
        let before = files(&setup.dir);
        let child = setup.installer.start(&setup.dir).unwrap();
        assert_eq!(wait(child, Duration::from_secs(90)).code(), Some(5));
        assert_eq!(files(&setup.dir), before);
    }

    #[test]
    #[ignore = "scripts/windows/verify-update-handoff.ps1 runs it"]
    fn setup_gives_up_without_changing_files_while_the_executable_is_locked() {
        use std::os::windows::fs::OpenOptionsExt;

        let setup = setup();
        let _locked = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(setup.dir.join("kbach-search.exe"))
            .unwrap();
        let before = files(&setup.dir);
        let child = setup.installer.start(&setup.dir).unwrap();
        assert_eq!(wait(child, Duration::from_secs(90)).code(), Some(5));
        assert_eq!(files(&setup.dir), before);
    }
}
