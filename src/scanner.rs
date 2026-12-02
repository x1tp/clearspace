use crate::model::*;
use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    time::{Duration, Instant, SystemTime},
};
use walkdir::WalkDir;

const LARGEST_LIMIT: usize = 3000;
const TEMP_LIMIT: usize = 10000;

/// Reads attributes and identity from the same handle without reading file contents.
pub fn file_snapshot(path: &Path) -> Result<(std::fs::Metadata, Option<FileIdentity>), String> {
    #[cfg(windows)]
    {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
        let file = std::fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_OPEN_NO_RECALL.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path)
            .map_err(|e| e.to_string())?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
            .map_err(|e| e.to_string())?;
        let meta = file.metadata().map_err(|e| e.to_string())?;
        Ok((
            meta,
            Some(FileIdentity {
                volume: info.dwVolumeSerialNumber as u64,
                index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
            }),
        ))
    }
    #[cfg(not(windows))]
    {
        Ok((
            std::fs::symlink_metadata(path).map_err(|e| e.to_string())?,
            None,
        ))
    }
}

pub fn drives() -> Vec<Drive> {
    sysinfo::Disks::new_with_refreshed_list()
        .list()
        .iter()
        .filter(|d| d.total_space() > 0)
        .map(|d| Drive {
            name: d.name().to_string_lossy().into_owned(),
            mount: d.mount_point().to_path_buf(),
            total: d.total_space(),
            available: d.available_space(),
        })
        .collect()
}

pub fn is_reparse(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub fn is_cloud(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & (0x1000 | 0x40000 | 0x400000) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

pub fn protected(path: &Path) -> bool {
    let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    if path.components().any(|c| {
        matches!(
            c.as_os_str().to_string_lossy().to_lowercase().as_str(),
            "$recycle.bin" | "system volume information" | ".git" | "$windows.~bt" | "recovery"
        )
    }) {
        return true;
    }
    if matches!(
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase()
            .as_str(),
        "pagefile.sys" | "hiberfil.sys" | "swapfile.sys" | "dumpstack.log.tmp"
    ) {
        return true;
    }
    for variable in [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ] {
        if let Some(root) = std::env::var_os(variable) {
            let root = root.to_string_lossy().replace('/', "\\").to_lowercase();
            // canonicalize on Windows introduces the verbatim prefix.
            let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
            if text == root || text.starts_with(&(root + "\\")) {
                return true;
            }
        }
    }
    false
}

fn excluded(path: &Path) -> bool {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if matches!(name.as_str(), "$recycle.bin" | "system volume information") {
        return true;
    }
    if let Some(root) = std::env::var_os("SystemRoot") {
        let text = path.to_string_lossy().replace('/', "\\").to_lowercase();
        let text = text.strip_prefix("\\\\?\\").unwrap_or(&text);
        let root = root.to_string_lossy().replace('/', "\\").to_lowercase();
        if text == root || text.starts_with(&(root + "\\")) {
            return true;
        }
    }
    false
}

fn retain_largest(heap: &mut BinaryHeap<Reverse<FileEntry>>, file: FileEntry, limit: usize) {
    if heap.len() < limit {
        heap.push(Reverse(file));
    } else if heap
        .peek()
        .is_some_and(|smallest| file.size > smallest.0.size)
    {
        heap.pop();
        heap.push(Reverse(file));
    }
}

pub fn start_scan(root: PathBuf) -> (Receiver<ScanEvent>, Arc<AtomicBool>) {
    let (tx, rx) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancel.clone();
    std::thread::spawn(move || {
        let result = scan(&root, &worker_cancel, |p| {
            let _ = tx.send(ScanEvent::Progress(p));
        });
        let _ = tx.send(match result {
            Ok(r) => ScanEvent::Finished(r),
            Err(e) => ScanEvent::Failed(e),
        });
    });
    (rx, cancel)
}

pub fn scan(
    root: &Path,
    cancel: &AtomicBool,
    mut progress_callback: impl FnMut(ScanProgress),
) -> Result<ScanResult, String> {
    let meta = std::fs::symlink_metadata(root)
        .map_err(|e| format!("Cannot open {}: {e}", root.display()))?;
    if !meta.is_dir() || is_reparse(&meta) {
        return Err("Choose an ordinary folder or drive, not a link or junction.".into());
    }
    let root = root.canonicalize().map_err(|e| e.to_string())?;
    if excluded(&root) {
        return Err("This Windows system location is excluded from scanning.".into());
    }
    std::fs::read_dir(&root).map_err(|e| format!("Cannot read this folder: {e}"))?;
    let temp_root = std::env::temp_dir().canonicalize().ok();
    let start = Instant::now();
    let mut last = Instant::now();
    let mut p = ScanProgress::default();
    let mut largest = BinaryHeap::new();
    let mut temporary = BinaryHeap::new();
    let mut folders: HashMap<PathBuf, FolderUsage> = HashMap::new();
    let mut iter = WalkDir::new(&root)
        .follow_links(false)
        .max_open(32)
        .into_iter();
    while let Some(item) = iter.next() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match item {
            Err(_) => p.skipped += 1,
            Ok(entry) => {
                let path = entry.path();
                let meta = match std::fs::symlink_metadata(path) {
                    Ok(m) => m,
                    Err(_) => {
                        p.skipped += 1;
                        continue;
                    }
                };
                if is_reparse(&meta) || is_cloud(&meta) || (entry.depth() > 0 && excluded(path)) {
                    p.skipped += 1;
                    if meta.is_dir() {
                        iter.skip_current_dir();
                    }
                    continue;
                }
                if !meta.is_file() {
                    continue;
                }
                p.files += 1;
                p.bytes = p.bytes.saturating_add(meta.len());
                let relative = path.strip_prefix(&root).unwrap_or(path);
                if relative.components().count() > 1 {
                    if let Some(component) = relative.components().next() {
                        let folder_path = root.join(component.as_os_str());
                        let folder =
                            folders
                                .entry(folder_path.clone())
                                .or_insert_with(|| FolderUsage {
                                    path: folder_path,
                                    ..Default::default()
                                });
                        folder.size = folder.size.saturating_add(meta.len());
                        folder.files += 1;
                    }
                }
                let modified = meta.modified().ok();
                let old = modified
                    .and_then(|m| SystemTime::now().duration_since(m).ok())
                    .is_some_and(|age| age > Duration::from_secs(24 * 3600));
                let temp = old && temp_root.as_ref().is_some_and(|t| path.starts_with(t));
                let retained = largest.len() < LARGEST_LIMIT
                    || largest
                        .peek()
                        .is_some_and(|f: &Reverse<FileEntry>| meta.len() > f.0.size)
                    || (temp
                        && (temporary.len() < TEMP_LIMIT
                            || temporary
                                .peek()
                                .is_some_and(|f: &Reverse<FileEntry>| meta.len() > f.0.size)));
                // Only retained candidates need an extra attributes-only identity query.
                let identity = if retained {
                    file_snapshot(path).ok().and_then(|(snapshot, identity)| {
                        (snapshot.is_file()
                            && !is_reparse(&snapshot)
                            && !is_cloud(&snapshot)
                            && snapshot.len() == meta.len()
                            && snapshot.modified().ok() == modified)
                            .then_some(identity)
                            .flatten()
                    })
                } else {
                    None
                };
                let can_recycle = path.to_str().is_some()
                    && !protected(path)
                    && (!cfg!(windows) || identity.is_some());
                let file = FileEntry {
                    size: meta.len(),
                    path: path.to_path_buf(),
                    modified,
                    identity,
                    temporary: temp,
                    can_recycle,
                };
                if temp {
                    retain_largest(&mut temporary, file.clone(), TEMP_LIMIT);
                }
                retain_largest(&mut largest, file, LARGEST_LIMIT);
                if last.elapsed() >= Duration::from_millis(150) {
                    p.current = path.to_string_lossy().into_owned();
                    progress_callback(p.clone());
                    last = Instant::now();
                }
            }
        }
    }
    let mut largest: Vec<_> = largest.into_iter().map(|r| r.0).collect();
    largest.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    let mut temporary: Vec<_> = temporary.into_iter().map(|r| r.0).collect();
    temporary.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    let mut folders: Vec<_> = folders.into_values().collect();
    folders.sort_unstable_by(|a, b| b.size.cmp(&a.size));
    Ok(ScanResult {
        root,
        largest,
        temporary,
        folders,
        progress: p,
        cancelled: cancel.load(Ordering::Relaxed),
        elapsed_seconds: start.elapsed().as_secs_f64(),
    })
}

pub fn export_report(result: &ScanResult, destination: &Path) -> Result<(), String> {
    let file_json = |f: &FileEntry| serde_json::json!({"path": f.path.to_string_lossy(), "bytes": f.size, "temporary": f.temporary, "can_recycle": f.can_recycle});
    let report = serde_json::json!({
        "root": result.root.to_string_lossy(), "files_scanned": result.progress.files, "logical_bytes": result.progress.bytes,
        "skipped_entries": result.progress.skipped, "cancelled": result.cancelled, "seconds": result.elapsed_seconds,
        "notes": "Logical sizes; protected, inaccessible, cloud and linked entries may be excluded. Largest list capped at 3000 and old temporary files at 10000. Paths are display strings: invalid Unicode is replaced, and such files cannot be recycled in this app. No files deleted by this report.",
        "largest_files": result.largest.iter().map(file_json).collect::<Vec<_>>(),
        "temporary_files": result.temporary.iter().map(file_json).collect::<Vec<_>>(),
        "folders": result.folders.iter().map(|f| serde_json::json!({"path":f.path.to_string_lossy(),"bytes":f.size,"files":f.files})).collect::<Vec<_>>()
    });
    // A new report must never overwrite existing user data (including scan candidates).
    use std::io::Write;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|e| e.to_string())?;
    file.write_all(
        serde_json::to_string_pretty(&report)
            .map_err(|e| e.to_string())?
            .as_bytes(),
    )
    .map_err(|e| e.to_string())
}
