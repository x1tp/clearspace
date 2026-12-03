#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use clearspace::{model, scanner, ui};

use std::{
    path::PathBuf,
    process::ExitCode,
    time::{Duration, Instant},
};

use eframe::egui;
use model::{ScanEvent, format_bytes};

#[cfg(windows)]
fn harden_dll_search_path() {
    use windows::Win32::System::LibraryLoader::{
        LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories,
    };
    let _ = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) };
}

#[cfg(not(windows))]
fn harden_dll_search_path() {}

fn main() -> ExitCode {
    harden_dll_search_path();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        attach_console();
        return cli(&args);
    }

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Clearspace")
            .with_icon(app_icon())
            .with_inner_size([1200.0, 820.0])
            .with_min_inner_size([950.0, 650.0]),
        ..Default::default()
    };
    match eframe::run_native(
        "Clearspace",
        options,
        Box::new(|cc| Ok(Box::new(ui::ClearspaceApp::new(cc)))),
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Clearspace failed to start: {e}");
            rfd::MessageDialog::new()
                .set_title("Clearspace could not start")
                .set_description(e.to_string())
                .set_level(rfd::MessageLevel::Error)
                .show();
            ExitCode::FAILURE
        }
    }
}

fn app_icon() -> egui::IconData {
    let size = 64;
    let mut rgba = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let dx = x as f32 - 31.5;
            let dy = y as f32 - 31.5;
            let radius = (dx * dx + dy * dy).sqrt();
            let white = (18.0..23.5).contains(&radius)
                || ((dx - 15.0).powi(2) + (dy + 16.0).powi(2) < 28.0);
            let color = if radius > 31.0 {
                [0, 0, 0, 0]
            } else if white {
                [255, 255, 255, 255]
            } else {
                [13, 148, 136, 255]
            };
            rgba.extend_from_slice(&color);
        }
    }
    egui::IconData {
        rgba,
        width: size as u32,
        height: size as u32,
    }
}

fn usage() {
    eprintln!("Usage: clearspace [--scan PATH [--json OUTPUT]]");
    eprintln!("  --scan PATH     Read-only scan of PATH; prints a summary");
    eprintln!("  --json OUTPUT   Write the full scan report as JSON to OUTPUT");
    eprintln!("Run without arguments to open the Clearspace window.");
}

fn cli(args: &[String]) -> ExitCode {
    let (mut scan, mut json) = (None, None);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--scan" => scan = it.next().map(PathBuf::from),
            "--json" => json = it.next().map(PathBuf::from),
            "-h" | "--help" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                usage();
                return ExitCode::from(2);
            }
        }
    }
    let Some(root) = scan else {
        eprintln!("Missing --scan PATH");
        usage();
        return ExitCode::from(2);
    };
    if !root.is_dir() {
        eprintln!("{} is not an accessible folder", root.display());
        return ExitCode::from(2);
    }

    let (rx, _cancel) = scanner::start_scan(root);
    let mut last: Option<Instant> = None;
    let result = loop {
        match rx.recv() {
            Ok(ScanEvent::Progress(p)) => {
                if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)) {
                    eprint!(
                        "\rScanning… {} files, {}, {} skipped    ",
                        p.files,
                        format_bytes(p.bytes),
                        p.skipped
                    );
                    last = Some(Instant::now());
                }
            }
            Ok(ScanEvent::Finished(result)) => break result,
            Ok(ScanEvent::Failed(e)) => {
                eprintln!("\nScan failed: {e}");
                return ExitCode::FAILURE;
            }
            Err(_) => {
                eprintln!("\nScan stopped unexpectedly before returning results");
                return ExitCode::FAILURE;
            }
        }
    };
    eprintln!();

    if let Some(dest) = json {
        if let Err(e) = scanner::export_report(&result, &dest) {
            eprintln!("Couldn't write report: {e}");
            return ExitCode::FAILURE;
        }
        println!("Report written to {}", dest.display());
        return ExitCode::SUCCESS;
    }

    let p = &result.progress;
    println!(
        "Scan of {}{}",
        result.root.display(),
        if result.cancelled { " (partial)" } else { "" }
    );
    println!(
        "  {} files, {}, {} skipped, {:.1} s",
        p.files,
        format_bytes(p.bytes),
        p.skipped,
        result.elapsed_seconds
    );
    let temp_bytes: u64 = result.temporary.iter().map(|e| e.size).sum();
    println!(
        "  {} temporary files older than 24 h ({})",
        result.temporary.len(),
        format_bytes(temp_bytes)
    );
    println!("\nTop folders:");
    for f in result.folders.iter().take(10) {
        println!("  {:>11}  {}", format_bytes(f.size), f.path.display());
    }
    println!("\nLargest files:");
    for e in result.largest.iter().take(20) {
        println!("  {:>11}  {}", format_bytes(e.size), e.path.display());
    }
    ExitCode::SUCCESS
}

/// Release builds use the Windows GUI subsystem, so attach to the launching
/// console (if any) to make CLI output visible.
#[cfg(windows)]
fn attach_console() {
    unsafe extern "system" {
        fn AttachConsole(process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_console() {}
