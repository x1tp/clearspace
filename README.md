Clearspace is a native Windows disk usage and cleanup app written in Rust with egui. All scanning and cleanup happens locally.

Double-click `dist\Clearspace.exe` to start. Choose a drive or folder, then scan. Review the largest files, old temporary files, and folder totals. Select individual files, review their exact paths and sizes, then explicitly confirm moving them to the Windows Recycle Bin. Nothing is selected or deleted automatically.

Moving files to the Recycle Bin usually does not free disk space immediately. Open the Recycle Bin to restore files or empty it yourself in Windows after reviewing its contents.

Scans show logical file sizes, not allocated disk blocks. Compressed files, hard links, sparse files, filesystem metadata and protected storage can make these totals differ from drive usage. Windows system folders, inaccessible entries, cloud placeholders, junctions and links are excluded and counted as skipped. Installed program folders are visible but protected from cleanup. The app keeps the 3,000 largest files and up to 10,000 old temporary files to bound memory use. Temporary candidates are files under your Windows user temporary directory last modified over 24 hours ago; age alone is not a guarantee that a file is unnecessary.

Folder totals include scanned descendants. Open a folder in the app to inspect it more closely. Cancelling returns a clearly marked partial scan. Cleanup checks the current path, link attributes, file size and modification time again. Changed files and files outside the scanned root are refused. Individual failures remain visible. A scan is a snapshot; scan again after making changes outside the app.

Export saves a local JSON report and never overwrites an existing file. Choose a new filename if one already exists. Reports contain full local paths.

To build from source, install the Rust MSVC toolchain and Visual Studio C++ build tools, then run `./build.ps1`. Dependency versions are recorded in `Cargo.lock`. Run the focused verification with `cargo test --release --test workflow -- --test-threads=1`. The recycle test uses only a uniquely named disposable file and verifies it exists in the real Windows Recycle Bin before restoring it.

Shortcuts: Ctrl+O chooses a folder, F5 rescans, Escape dismisses the review dialog. File rows also offer a right-click menu for revealing or copying a path.

Website: https://windows-apps.co.uk
License: MIT — © 2026 windows-apps.co.uk (see LICENSE)

## Code signing policy

See the [code signing policy](CODE_SIGNING_POLICY.md) for signing status, signing scope and privacy.

## Microsoft Store / MSIX packaging

On Windows with the Windows SDK installed, run `pwsh -File packaging/build-msix.ps1` to build an unsigned x64 MSIX in `dist/`. Use `-SkipBuild` with existing release executables. See the [packaging script](packaging/build-msix.ps1) for the version, publisher and output options.

For Store submission, match the package name, publisher and publisher display name to the Partner Center identity. Set the repository variable `MSIX_PUBLISHER` for Actions builds or pass `-Publisher` locally. Keep the fourth version component at zero and follow the Store’s version requirements. Store certification and signing take place in Partner Center.

## Security

See the [security policy](SECURITY.md) for private vulnerability reporting and SHA-256 verification.
