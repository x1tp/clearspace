use clearspace::{cleanup, scanner};
use std::{
    path::PathBuf,
    sync::atomic::AtomicBool,
    time::{Duration, SystemTime},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let id = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            std::env::temp_dir().join(format!("clearspace-test-{}-{id}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Only disposable files created by this test; never follow external links.
        if self.0.parent() == Some(std::env::temp_dir().as_path())
            && self
                .0
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("clearspace-test-")
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn scan_accounts_for_nested_files_old_temp_and_cancellation() {
    let f = Fixture::new();
    std::fs::create_dir(f.0.join("nested")).unwrap();
    std::fs::write(f.0.join("a.txt"), [1u8; 80]).unwrap();
    let old = f.0.join("nested/old.tmp");
    std::fs::write(&old, [2u8; 200]).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&old)
        .unwrap()
        .set_modified(SystemTime::now() - Duration::from_secs(172800))
        .unwrap();
    let result = scanner::scan(&f.0, &AtomicBool::new(false), |_| {}).unwrap();
    assert_eq!((result.progress.files, result.progress.bytes), (2, 280));
    assert_eq!(result.largest[0].size, 200);
    assert_eq!(result.folders[0].size, 200);
    assert_eq!(result.temporary.len(), 1);
    assert!(!result.cancelled);
    let cancelled = scanner::scan(&f.0, &AtomicBool::new(true), |_| {}).unwrap();
    assert!(cancelled.cancelled);
    assert_eq!(cancelled.progress.files, 0);
    let output = f.0.join("report.json");
    scanner::export_report(&result, &output).unwrap();
    assert!(scanner::export_report(&result, &output).is_err());
}

#[test]
fn cleanup_rejects_changed_outside_and_protected_files() {
    let f = Fixture::new();
    let other = Fixture::new();
    std::fs::write(f.0.join("keep.txt"), "before").unwrap();
    let result = scanner::scan(&f.0, &AtomicBool::new(false), |_| {}).unwrap();
    let file = &result.largest[0];
    assert!(cleanup::validate(&f.0, file).is_ok());
    assert!(cleanup::validate(&other.0, file).is_err());
    std::fs::write(&file.path, "changed after scan").unwrap();
    let report = cleanup::recycle_files(&f.0, std::slice::from_ref(file));
    assert!(report.succeeded.is_empty());
    assert_eq!(report.failures.len(), 1);
    assert!(file.path.exists());
    assert!(scanner::protected(&PathBuf::from("C:\\pagefile.sys")));
    assert!(scanner::protected(&PathBuf::from(
        "D:\\project\\.git\\objects\\file"
    )));
}

#[test]
#[cfg(windows)]
fn cleanup_rejects_replacement_with_the_same_size_and_timestamp() {
    let f = Fixture::new();
    let path = f.0.join("reviewed.txt");
    std::fs::write(&path, "original").unwrap();
    let result = scanner::scan(&f.0, &AtomicBool::new(false), |_| {}).unwrap();
    let entry = &result.largest[0];
    // Keep the old file alive so Windows cannot reuse its file identity.
    std::fs::rename(&path, f.0.join("original-kept.txt")).unwrap();
    std::fs::write(&path, "replaced").unwrap();
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(entry.modified.unwrap())
        .unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().len(), entry.size);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().ok(),
        entry.modified
    );
    assert!(cleanup::validate(&result.root, entry).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "replaced");
}

#[test]
#[cfg(windows)]
fn recycle_and_restore_only_a_disposable_fixture() {
    let f = Fixture::new();
    let path = f.0.join("clearspace-disposable-smoke");
    std::fs::write(&path, "Clearspace disposable recycle verification").unwrap();
    let result = scanner::scan(&f.0, &AtomicBool::new(false), |_| {}).unwrap();
    let report = cleanup::recycle_files(&f.0, &result.largest);
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(report.succeeded.len(), 1);
    assert!(!path.exists());
    let item = trash::os_limited::list()
        .unwrap()
        .into_iter()
        .find(|item| {
            item.original_path()
                .to_string_lossy()
                .eq_ignore_ascii_case(&path.to_string_lossy())
        })
        .expect("The exact disposable file must exist in the real Windows Recycle Bin");
    trash::os_limited::restore_all([item]).unwrap();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "Clearspace disposable recycle verification"
    );
}
