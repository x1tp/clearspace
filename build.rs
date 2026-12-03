use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    println!("cargo:rustc-link-arg=/DEPENDENTLOADFLAG:0x800");

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let rc_path = out_dir.join("clearspace.rc");
    let res_path = out_dir.join("clearspace.res");
    let resource = r#"LANGUAGE 0x09, 0x01

1 VERSIONINFO
FILEVERSION 0,1,0,0
PRODUCTVERSION 0,1,0,0
FILEOS 0x00040004
FILETYPE 0x00000001
BEGIN
    BLOCK "StringFileInfo"
    BEGIN
        BLOCK "040904B0"
        BEGIN
            VALUE "CompanyName", "windows-apps.co.uk"
            VALUE "FileDescription", "Clearspace Disk Usage Explorer & Cleanup Assistant"
            VALUE "FileVersion", "0.1.0.0"
            VALUE "InternalName", "clearspace"
            VALUE "LegalCopyright", "© 2026 windows-apps.co.uk"
            VALUE "OriginalFilename", "Clearspace.exe"
            VALUE "ProductName", "Clearspace"
            VALUE "ProductVersion", "0.1.0.0"
        END
    END
    BLOCK "VarFileInfo"
    BEGIN
        VALUE "Translation", 0x0409, 1200
    END
END
"#;
    std::fs::write(&rc_path, resource).expect("failed to write clearspace.rc");

    let rc_exe = find_rc_exe().expect("Windows SDK rc.exe not found");
    let status = Command::new(rc_exe)
        .args(["/nologo", "/c65001", "/fo"])
        .arg(&res_path)
        .arg(&rc_path)
        .status()
        .expect("failed to execute rc.exe");
    assert!(
        status.success(),
        "rc.exe failed to compile {}",
        rc_path.display()
    );
    println!("cargo:rustc-link-arg-bin=clearspace={}", res_path.display());
}

fn find_rc_exe() -> Option<PathBuf> {
    if Command::new("rc.exe").arg("/?").output().is_ok() {
        return Some(PathBuf::from("rc.exe"));
    }
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = std::fs::read_dir(kits)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    versions.sort();
    versions
        .into_iter()
        .rev()
        .map(|version| version.join(r"x64\rc.exe"))
        .find(|candidate| candidate.is_file())
}
