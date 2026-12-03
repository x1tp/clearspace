use crate::{model::*, scanner};
use std::path::{Path, PathBuf};

pub fn validate(root: &Path, entry: &FileEntry) -> Result<PathBuf, String> {
    if entry.path.to_str().is_none() {
        return Err(
            "This filename cannot be displayed faithfully for review. Manage it in Explorer."
                .into(),
        );
    }
    if !entry.can_recycle || scanner::protected(&entry.path) {
        return Err("Protected location: use Windows or the application's own uninstaller.".into());
    }
    let root = root
        .canonicalize()
        .map_err(|e| format!("Scan folder unavailable: {e}"))?;
    let original = &entry.path;
    let resolved = original
        .canonicalize()
        .map_err(|e| format!("File unavailable: {e}"))?;
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        if !matches!(resolved.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::Disk(_)))
        {
            return Err("Only files on local drives can be recycled here.".into());
        }
    }
    if resolved == root || !resolved.starts_with(&root) || resolved != *original {
        return Err("File location changed or is outside the scanned folder. Scan again.".into());
    }
    for ancestor in original.ancestors() {
        let meta = std::fs::symlink_metadata(ancestor).map_err(|e| e.to_string())?;
        if scanner::is_reparse(&meta) || scanner::is_cloud(&meta) {
            return Err("Links, junctions and cloud placeholders cannot be recycled here.".into());
        }
    }
    let (meta, identity) = scanner::file_snapshot(original)?;
    if !meta.is_file()
        || scanner::is_reparse(&meta)
        || scanner::is_cloud(&meta)
        || meta.len() != entry.size
        || meta.modified().ok() != entry.modified
        || identity != entry.identity
        || (cfg!(windows) && identity.is_none())
    {
        return Err("File changed since scanning. Scan again before recycling.".into());
    }
    Ok(resolved)
}

pub fn recycle_files(root: &Path, entries: &[FileEntry]) -> RecycleReport {
    let mut report = RecycleReport::default();
    let mut seen = std::collections::HashSet::new();
    for entry in entries {
        if !seen.insert(entry.path.clone()) {
            continue;
        }
        match validate(root, entry).and_then(|path| recycle_one(&path, root, entry)) {
            Ok(()) => {
                if entry.path.exists() {
                    report.failures.push((
                        entry.path.clone(),
                        "Windows did not remove the original file.".into(),
                    ));
                } else {
                    report.succeeded.push(entry.path.clone());
                    report.bytes = report.bytes.saturating_add(entry.size);
                }
            }
            Err(e) => report.failures.push((entry.path.clone(), e)),
        }
    }
    report
}

#[cfg(windows)]
fn recycle_one(path: &Path, root: &Path, entry: &FileEntry) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{System::Com::*, UI::Shell::*},
        core::PCWSTR,
    };
    // Each worker owns its COM apartment. RECYCLEONDELETE explicitly requests recycling;
    // there is no permanent-delete fallback in this application.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|e| e.to_string())?;
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe {
                    CoUninitialize();
                }
            }
        }
        let _apartment = Apartment;
        let operation: IFileOperation =
            CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| e.to_string())?;
        operation
            .SetOperationFlags(
                FOF_NO_UI
                    | FOF_WANTNUKEWARNING
                    | FOFX_RECYCLEONDELETE
                    | FOFX_ADDUNDORECORD
                    | FOFX_EARLYFAILURE
                    | FOF_NO_CONNECTED_ELEMENTS,
            )
            .map_err(|e| e.to_string())?;
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.starts_with(&[92, 92, 63, 92]) {
            wide.drain(..4);
        }
        wide.push(0);
        let item: IShellItem =
            SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).map_err(|e| e.to_string())?;
        recycle_sink::check_shell_path(&item, path).map_err(|e| e.to_string())?;
        let outcome = std::sync::Arc::new(std::sync::Mutex::new(None));
        let sink: IFileOperationProgressSink = recycle_sink::RecycleSink {
            root: root.to_path_buf(),
            entry: entry.clone(),
            outcome: outcome.clone(),
        }
        .into();
        operation
            .DeleteItem(&item, &sink)
            .map_err(|e| e.to_string())?;
        operation.PerformOperations().map_err(|e| e.to_string())?;
        if operation
            .GetAnyOperationsAborted()
            .map_err(|e| e.to_string())?
            .as_bool()
        {
            return Err("Windows cancelled recycling. The file may be in use or recycling may be unavailable.".into());
        }
        outcome
            .lock()
            .map_err(|_| "Cannot read recycling result.")?
            .take()
            .ok_or("Windows did not confirm that the file reached the Recycle Bin.")??;
    }
    Ok(())
}

#[cfg(not(windows))]
fn recycle_one(_path: &Path, _root: &Path, _entry: &FileEntry) -> Result<(), String> {
    Err("Recycling is currently supported on Windows only.".into())
}

#[cfg(windows)]
mod recycle_sink {
    use super::*;
    use std::{
        os::windows::ffi::OsStringExt,
        sync::{Arc, Mutex},
    };
    use windows::{
        Win32::{Foundation::E_ABORT, System::Com::CoTaskMemFree, UI::Shell::*},
        core::{Error, HRESULT, PCWSTR, Ref, Result as WResult, implement},
    };

    pub fn check_shell_path(item: &IShellItem, expected: &Path) -> WResult<()> {
        let raw = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH)? };
        let path = PathBuf::from(std::ffi::OsString::from_wide(unsafe { raw.as_wide() }));
        unsafe {
            CoTaskMemFree(Some(raw.0.cast()));
        }
        if path.canonicalize().ok().as_deref() != Some(expected) {
            return Err(Error::new(
                E_ABORT,
                "Windows resolved a different file path. Scan again.",
            ));
        }
        Ok(())
    }

    #[implement(IFileOperationProgressSink)]
    pub struct RecycleSink {
        pub root: PathBuf,
        pub entry: FileEntry,
        pub outcome: Arc<Mutex<Option<Result<(), String>>>>,
    }
    impl IFileOperationProgressSink_Impl for RecycleSink_Impl {
        fn PreDeleteItem(&self, flags: u32, item: Ref<IShellItem>) -> WResult<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                return Err(Error::new(
                    E_ABORT,
                    "Windows is not attempting to recycle this file.",
                ));
            }
            // Recheck immediately before Shell acts. This narrows, but cannot eliminate,
            // the race between pathname validation and the Shell's filesystem operation.
            let expected = validate(&self.root, &self.entry).map_err(|e| Error::new(E_ABORT, e))?;
            check_shell_path(item.ok()?, &expected)
        }
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            result: HRESULT,
            recycled: Ref<IShellItem>,
        ) -> WResult<()> {
            let result = result.ok().map_err(|e| e.to_string()).and_then(|_| {
                if recycled.is_null() { Err("Windows did not return a Recycle Bin item; recycling could not be confirmed.".into()) }
                else { Ok(()) }
            });
            *self
                .outcome
                .lock()
                .map_err(|_| Error::from_hresult(E_ABORT))? = Some(result);
            Ok(())
        }
        fn StartOperations(&self) -> WResult<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> WResult<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> WResult<()> {
            Ok(())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> WResult<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> WResult<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> WResult<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> WResult<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> WResult<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> WResult<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> WResult<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> WResult<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> WResult<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> WResult<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> WResult<()> {
            Ok(())
        }
    }
}

#[cfg(windows)]
fn windows_explorer_exe() -> Result<PathBuf, String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;

    let mut buffer = [0u16; 32768];
    let len = unsafe { GetWindowsDirectoryW(Some(&mut buffer)) } as usize;
    if len == 0 || len >= buffer.len() {
        return Err("Could not locate the Windows directory".into());
    }
    Ok(PathBuf::from(OsString::from_wide(&buffer[..len])).join("explorer.exe"))
}

#[cfg(not(windows))]
fn windows_explorer_exe() -> Result<PathBuf, String> {
    Ok(PathBuf::from("explorer.exe"))
}

pub fn reveal(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("This path is no longer available.".into());
    }
    // Explorer's select syntax is a single argument; never pass paths through a shell.
    let mut argument = std::ffi::OsString::from("/select,");
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt, OsStringExt};
        let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        let wide = if wide.starts_with(&[92, 92, 63, 92]) {
            &wide[4..]
        } else {
            &wide
        };
        argument.push(std::ffi::OsString::from_wide(wide));
    }
    #[cfg(not(windows))]
    argument.push(path.as_os_str());
    std::process::Command::new(windows_explorer_exe()?)
        .arg(argument)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn open_recycle_bin() -> Result<(), String> {
    std::process::Command::new(windows_explorer_exe()?)
        .arg("shell:RecycleBinFolder")
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}
