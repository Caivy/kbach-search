//! Search location identity is independent of a volume's current mount path.
use crate::index::{cache_base, default_db, Index};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
pub type LocationId = String;
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Root {
    Volume {
        serial: u32,
        label: String,
        mount: Option<PathBuf>,
    },
    Folder(PathBuf),
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchLocation {
    pub id: LocationId,
    pub root: Root,
    pub excluded: Vec<PathBuf>,
}
impl SearchLocation {
    pub fn folder(path: &Path) -> Result<Self> {
        let path = path.canonicalize()?;
        Ok(Self {
            id: default_db(&path)
                .parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into(),
            root: Root::Folder(path),
            excluded: crate::config::default_excluded(),
        })
    }
    /// Resolve a volume serial after drive letters or mount paths change.
    pub fn refresh(&mut self, platform: &impl VolumePlatform) -> Result<()> {
        if let Root::Volume {
            serial,
            label,
            mount,
        } = &mut self.root
        {
            let current = platform.lookup(*serial)?;
            *mount = current.as_ref().map(|v| v.mount.clone());
            if let Some(volume) = current {
                *label = volume.label;
            }
        }
        Ok(())
    }
    pub fn mount(&self) -> Option<&Path> {
        match &self.root {
            Root::Folder(p) => Some(p),
            Root::Volume { mount, .. } => mount.as_deref(),
        }
    }
    pub fn db_path(&self) -> PathBuf {
        match &self.root {
            Root::Volume { serial, .. } => cache_base()
                .join(format!("volume-{serial:08x}"))
                .join("index.sqlite"),
            Root::Folder(p) => default_db(p),
        }
    }
    /// Where the location is mounted right now, if it is connected.
    pub(crate) fn current_mount(&self) -> Result<Option<PathBuf>> {
        #[cfg(windows)]
        if let Root::Volume { serial, .. } = &self.root {
            return Ok(SystemVolumes
                .lookup(*serial)?
                .map(|v| v.mount)
                .filter(|m| m.is_dir()));
        }
        Ok(self.mount().filter(|p| p.is_dir()).map(Path::to_path_buf))
    }
    pub fn open(&self) -> Result<Option<Index>> {
        self.current_mount()?
            .map(|m| Index::open(&m, Some(&self.db_path())))
            .transpose()
    }
    /// A read-only view for searching while another connection indexes.
    pub fn open_read(&self) -> Result<Option<Index>> {
        match self.current_mount()? {
            Some(m) => Index::open_read(&m, &self.db_path()),
            None => Ok(None),
        }
    }
}
#[derive(Debug, Clone)]
pub struct Volume {
    pub serial: u32,
    pub label: String,
    pub mount: PathBuf,
    pub fixed: bool,
}
pub trait VolumePlatform {
    fn volumes(&self) -> Result<Vec<Volume>>;
    fn lookup(&self, serial: u32) -> Result<Option<Volume>> {
        Ok(self.volumes()?.into_iter().find(|v| v.serial == serial))
    }
}
pub struct SystemVolumes;
#[cfg(not(windows))]
impl VolumePlatform for SystemVolumes {
    fn volumes(&self) -> Result<Vec<Volume>> {
        use sha1::Digest;
        let serial = u32::from_le_bytes(sha1::Sha1::digest(b"/")[..4].try_into()?);
        Ok(vec![Volume {
            serial,
            label: "Filesystem".into(),
            mount: "/".into(),
            fixed: true,
        }])
    }
}
#[cfg(windows)]
impl VolumePlatform for SystemVolumes {
    fn volumes(&self) -> Result<Vec<Volume>> {
        use windows::{core::PCWSTR, Win32::Storage::FileSystem::*};
        let mut buf = vec![0u16; 512];
        let len = unsafe { GetLogicalDriveStringsW(Some(&mut buf)) } as usize;
        anyhow::ensure!(len < buf.len(), "drive list exceeded buffer");
        let mut out = Vec::new();
        for root in buf[..len].split(|c| *c == 0).filter(|s| !s.is_empty()) {
            let wide: Vec<u16> = root.iter().copied().chain([0]).collect();
            let ptr = PCWSTR(wide.as_ptr());
            let kind = unsafe { GetDriveTypeW(ptr) };
            if kind != 2 && kind != 3 {
                continue;
            }
            let mut serial = 0;
            let mut label = [0u16; 261];
            if unsafe {
                GetVolumeInformationW(ptr, Some(&mut label), Some(&mut serial), None, None, None)
            }
            .is_err()
            {
                continue;
            }
            let end = label.iter().position(|v| *v == 0).unwrap_or(label.len());
            out.push(Volume {
                serial,
                label: String::from_utf16_lossy(&label[..end]),
                mount: String::from_utf16_lossy(root).into(),
                fixed: kind == 3,
            });
        }
        Ok(out)
    }
}
