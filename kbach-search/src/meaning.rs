//! Meaning search is optional: off by default, and its model downloads only when it is switched on.
//! What saving the switch does, and the one-line status Options shows under it.

/// The model download, as the app last saw it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Download {
    #[default]
    Idle,
    Running {
        done: u64,
        total: u64,
    },
    Failed(String),
}

/// What saving Options has to do for meaning search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnSave {
    Nothing,
    /// Switched on without the model: download it, then index.
    Download,
    /// Switched on with the model already here: index, which embeds the passages.
    Embed,
    /// Switched off: stop any download, and index again without the embedder.
    Stop,
}

pub fn on_save(was_on: bool, on: bool, installed: bool, download: &Download) -> OnSave {
    match (was_on, on) {
        (_, true) if !installed => match download {
            Download::Running { .. } => OnSave::Nothing,
            // Apply again retries a failed download.
            Download::Idle | Download::Failed(_) => OnSave::Download,
        },
        (false, true) => OnSave::Embed,
        (true, false) => OnSave::Stop,
        _ => OnSave::Nothing,
    }
}

/// Whole megabytes as Windows counts them (MiB).
pub fn megabytes(bytes: u64) -> u64 {
    (bytes + (1 << 19)) >> 20
}

/// The line under the "Find by meaning" switch. `device` is where the model runs, once loaded.
pub fn status(on: bool, installed: bool, download: &Download, device: &str, size: u64) -> String {
    let size = megabytes(size);
    match download {
        Download::Running { done, total } => {
            return format!(
                "Downloading {} of {} MB",
                megabytes(*done),
                megabytes(*total)
            )
        }
        Download::Failed(error) if on && !installed => {
            return format!("Download failed: {error}. Select Apply to try again.")
        }
        _ => {}
    }
    match (on, installed) {
        (true, true) if device.is_empty() => "On".into(),
        (true, true) => device.into(),
        (true, false) => format!("Downloads a {size} MB model when you select Apply"),
        (false, true) => format!("Off. The model is downloaded ({size} MB)"),
        (false, false) => format!("Off. Switching it on downloads a {size} MB model"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_on_downloads_only_a_missing_model() {
        assert_eq!(
            on_save(false, true, false, &Download::Idle),
            OnSave::Download
        );
        assert_eq!(on_save(false, true, true, &Download::Idle), OnSave::Embed);
        let running = Download::Running { done: 1, total: 2 };
        assert_eq!(on_save(false, true, false, &running), OnSave::Nothing);
    }

    #[test]
    fn apply_retries_a_failed_download() {
        let failed = Download::Failed("timed out".into());
        assert_eq!(on_save(true, true, false, &failed), OnSave::Download);
        assert_eq!(on_save(true, true, true, &Download::Idle), OnSave::Nothing);
    }

    #[test]
    fn switching_off_stops_and_staying_off_does_nothing() {
        assert_eq!(on_save(true, false, true, &Download::Idle), OnSave::Stop);
        let running = Download::Running { done: 1, total: 2 };
        assert_eq!(on_save(true, false, false, &running), OnSave::Stop);
        assert_eq!(
            on_save(false, false, false, &Download::Idle),
            OnSave::Nothing
        );
    }

    #[test]
    fn the_status_names_the_size_progress_and_device() {
        let size = 444_614_599;
        assert_eq!(
            status(false, false, &Download::Idle, "", size),
            "Off. Switching it on downloads a 424 MB model"
        );
        assert_eq!(
            status(
                true,
                false,
                &Download::Running {
                    done: 120 << 20,
                    total: size
                },
                "",
                size
            ),
            "Downloading 120 of 424 MB"
        );
        assert_eq!(
            status(
                true,
                false,
                &Download::Failed("no network".into()),
                "",
                size
            ),
            "Download failed: no network. Select Apply to try again."
        );
        assert_eq!(
            status(true, true, &Download::Idle, "Meaning search on CPU", size),
            "Meaning search on CPU"
        );
        assert_eq!(
            status(false, true, &Download::Failed("old".into()), "", size),
            "Off. The model is downloaded (424 MB)"
        );
    }
}
