use std::{path::PathBuf, time::SystemTime};

#[derive(Clone, Debug)]
pub struct Drive {
    pub name: String,
    pub mount: PathBuf,
    pub total: u64,
    pub available: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileIdentity {
    pub volume: u64,
    pub index: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileEntry {
    pub size: u64,
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
    pub identity: Option<FileIdentity>,
    pub temporary: bool,
    pub can_recycle: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FolderUsage {
    pub path: PathBuf,
    pub size: u64,
    pub files: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ScanProgress {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub current: String,
}

#[derive(Clone, Debug)]
pub struct ScanResult {
    pub root: PathBuf,
    pub largest: Vec<FileEntry>,
    pub temporary: Vec<FileEntry>,
    pub folders: Vec<FolderUsage>,
    pub progress: ScanProgress,
    pub cancelled: bool,
    pub elapsed_seconds: f64,
}

pub enum ScanEvent {
    Progress(ScanProgress),
    Finished(ScanResult),
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct RecycleReport {
    pub succeeded: Vec<PathBuf>,
    pub bytes: u64,
    pub failures: Vec<(PathBuf, String)>,
}

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut n = bytes as f64;
    let mut u = 0;
    while n >= 1024.0 && u < 4 {
        n /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else {
        format!("{n:.1} {}", UNITS[u])
    }
}
