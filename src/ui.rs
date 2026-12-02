use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use eframe::egui::{
    self, Align, Align2, Button, Checkbox, Color32, CornerRadius, FontFamily, FontId, Frame, Key,
    Label, Layout, Margin, Modifiers, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit,
    UiBuilder, pos2, vec2,
};

use crate::{
    cleanup,
    model::{
        FileEntry, FolderUsage, RecycleReport, ScanEvent, ScanProgress, ScanResult, format_bytes,
    },
    scanner,
};

const BG: Color32 = Color32::from_rgb(249, 247, 243);
const CARD: Color32 = Color32::WHITE;
const BORDER: Color32 = Color32::from_rgb(232, 227, 218);
const STRIPE: Color32 = Color32::from_rgb(252, 250, 247);
const HOVER: Color32 = Color32::from_rgb(242, 247, 246);
const NAVY: Color32 = Color32::from_rgb(17, 30, 52);
const NAVY_HI: Color32 = Color32::from_rgb(33, 51, 84);
const NAVY_HOVER: Color32 = Color32::from_rgb(25, 40, 67);
const NAVY_TEXT: Color32 = Color32::from_rgb(204, 213, 228);
const NAVY_MUTED: Color32 = Color32::from_rgb(130, 146, 172);
const TEAL: Color32 = Color32::from_rgb(13, 148, 136);
const TEAL_DARK: Color32 = Color32::from_rgb(15, 118, 110);
const TEAL_SOFT: Color32 = Color32::from_rgb(222, 242, 238);
const TEXT: Color32 = Color32::from_rgb(28, 35, 48);
const MUTED: Color32 = Color32::from_rgb(106, 114, 128);
const TRACK: Color32 = Color32::from_rgb(237, 233, 226);
const AMBER: Color32 = Color32::from_rgb(214, 128, 24);
const DANGER: Color32 = Color32::from_rgb(185, 56, 47);
const DANGER_SOFT: Color32 = Color32::from_rgb(252, 236, 233);
const ROW_H: f32 = 46.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Overview,
    Largest,
    Temporary,
    Folders,
}

impl View {
    const ALL: [View; 4] = [
        View::Overview,
        View::Largest,
        View::Temporary,
        View::Folders,
    ];

    fn title(self) -> &'static str {
        match self {
            View::Overview => "Overview",
            View::Largest => "Largest files",
            View::Temporary => "Temporary files",
            View::Folders => "Folders",
        }
    }

    fn description(self) -> &'static str {
        match self {
            View::Overview => {
                "See where your disk space goes. Pick a drive or folder and Clearspace maps it — nothing changes until you decide."
            }
            View::Largest => {
                "The biggest individual files found in the last scan. Select files you no longer need and review them before recycling."
            }
            View::Temporary => {
                "Review temporary files last modified over 24 hours ago. Older files may still be needed by your apps."
            }
            View::Folders => {
                "Folders ranked by total size. Open a folder to scan it on its own and drill down further."
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SortKey {
    Size,
    Name,
    Secondary,
}

enum Action {
    Scan(PathBuf),
    TempScan,
    ChooseFolder,
    Stop,
    Reveal(PathBuf),
    Copy(String),
    Toggle(PathBuf, bool),
    SetView(View),
    Sort(SortKey),
    SelectShown,
    ClearSelection,
    Review,
    RefreshDrives,
    Export,
    OpenBin,
    DismissError,
    DismissReport,
}

struct ScanJob {
    rx: Receiver<ScanEvent>,
    cancel: Arc<AtomicBool>,
    progress: ScanProgress,
    root: PathBuf,
    temp: bool,
    started: Instant,
    stopping: bool,
}

struct RecycleJob {
    rx: Receiver<RecycleReport>,
}

type CacheKey = (View, String, SortKey, bool, u64);

pub struct ClearspaceApp {
    drives: Vec<crate::model::Drive>,
    root: PathBuf,
    view: View,
    result: Option<ScanResult>,
    generation: u64,
    scan: Option<ScanJob>,
    recycle: Option<RecycleJob>,
    selection: HashSet<PathBuf>,
    search: String,
    sort: SortKey,
    descending: bool,
    cache_key: Option<CacheKey>,
    cache: Vec<usize>,
    review: Option<Vec<FileEntry>>,
    report: Option<RecycleReport>,
    error: Option<String>,
    notice: Option<(String, Instant)>,
}

impl ClearspaceApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_style(&cc.egui_ctx);
        Self {
            drives: scanner::drives(),
            root: default_root(),
            view: View::Overview,
            result: None,
            generation: 0,
            scan: None,
            recycle: None,
            selection: HashSet::new(),
            search: String::new(),
            sort: SortKey::Size,
            descending: true,
            cache_key: None,
            cache: Vec::new(),
            review: None,
            report: None,
            error: None,
            notice: None,
        }
    }

    fn busy(&self) -> bool {
        self.scan.is_some() || self.recycle.is_some()
    }

    fn start_scan(&mut self, root: PathBuf, temp: bool) {
        if self.busy() || self.review.is_some() {
            return;
        }
        if !root.is_dir() {
            self.error = Some(format!("{} is not an accessible folder.", root.display()));
            return;
        }
        self.error = None;
        let (rx, cancel) = scanner::start_scan(root.clone());
        self.root = root.clone();
        self.scan = Some(ScanJob {
            rx,
            cancel,
            progress: ScanProgress::default(),
            root,
            temp,
            started: Instant::now(),
            stopping: false,
        });
    }

    fn choose_folder(&mut self) {
        if self.busy() {
            return;
        }
        let dialog = rfd::FileDialog::new()
            .set_title("Choose a folder to scan")
            .set_directory(&self.root);
        if let Some(path) = dialog.pick_folder() {
            self.start_scan(path, false);
        }
    }

    fn export(&mut self) {
        let Some(result) = &self.result else { return };
        let dialog = rfd::FileDialog::new()
            .set_title("Export scan report")
            .set_file_name("clearspace-report.json")
            .add_filter("JSON", &["json"]);
        if let Some(dest) = dialog.save_file() {
            match scanner::export_report(result, &dest) {
                Ok(()) => {
                    self.notice = Some((
                        format!("Report saved to {}", dest.display()),
                        Instant::now(),
                    ))
                }
                Err(e) => self.error = Some(format!("Couldn't export the report: {e}")),
            }
        }
    }

    fn poll(&mut self) {
        if let Some(job) = &mut self.scan {
            let mut outcome = None;
            loop {
                match job.rx.try_recv() {
                    Ok(ScanEvent::Progress(p)) => job.progress = p,
                    Ok(ScanEvent::Finished(r)) => {
                        outcome = Some(Ok(r));
                        break;
                    }
                    Ok(ScanEvent::Failed(e)) => {
                        outcome = Some(Err(e));
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        outcome = Some(Err(
                            "the scanner stopped unexpectedly before returning results".to_owned(),
                        ));
                        break;
                    }
                }
            }
            if let Some(outcome) = outcome {
                let temp = job.temp;
                self.scan = None;
                match outcome {
                    Ok(result) => {
                        self.root = result.root.clone();
                        self.selection.clear();
                        self.result = Some(result);
                        self.generation += 1;
                        if temp {
                            self.view = View::Temporary;
                        }
                    }
                    Err(e) => self.error = Some(format!("Scan failed: {e}")),
                }
            }
        }

        let message = self.recycle.as_ref().map(|job| job.rx.try_recv());
        match message {
            Some(Ok(report)) => {
                self.recycle = None;
                self.review = None;
                self.apply_report(report);
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.recycle = None;
                self.review = None;
                self.error = Some("The cleanup worker stopped unexpectedly. Some files may already be in the Recycle Bin — rescan to confirm.".to_owned());
                self.drives = scanner::drives();
            }
            _ => {}
        }
    }

    fn apply_report(&mut self, report: RecycleReport) {
        let moved: HashSet<&PathBuf> = report.succeeded.iter().collect();
        if let Some(result) = &mut self.result {
            let mut accounted = HashSet::new();
            for entry in result.largest.iter().chain(&result.temporary) {
                if moved.contains(&entry.path) && accounted.insert(&entry.path) {
                    if let Ok(relative) = entry.path.strip_prefix(&result.root) {
                        if relative.components().count() > 1 {
                            if let Some(first) = relative.components().next() {
                                let parent = result.root.join(first.as_os_str());
                                if let Some(folder) =
                                    result.folders.iter_mut().find(|f| f.path == parent)
                                {
                                    folder.size = folder.size.saturating_sub(entry.size);
                                    folder.files = folder.files.saturating_sub(1);
                                }
                            }
                        }
                    }
                }
            }
            result.progress.files = result
                .progress
                .files
                .saturating_sub(report.succeeded.len() as u64);
            result.progress.bytes = result.progress.bytes.saturating_sub(report.bytes);
            result.folders.sort_unstable_by(|a, b| b.size.cmp(&a.size));
            result.largest.retain(|e| !moved.contains(&e.path));
            result.temporary.retain(|e| !moved.contains(&e.path));
        }
        for path in &report.succeeded {
            self.selection.remove(path);
        }
        self.generation += 1;
        self.drives = scanner::drives();
        self.report = Some(report);
    }

    fn start_recycle(&mut self) {
        if self.busy() {
            return;
        }
        let (Some(items), Some(result)) = (&self.review, &self.result) else {
            return;
        };
        let entries = items.clone();
        let root = result.root.clone();
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let report = cleanup::recycle_files(&root, &entries);
            let _ = tx.send(report);
        });
        self.report = None;
        self.recycle = Some(RecycleJob { rx });
    }

    fn selected_entries(&self) -> Vec<FileEntry> {
        let Some(r) = &self.result else {
            return Vec::new();
        };
        let mut seen = HashSet::new();
        let mut out: Vec<FileEntry> = r
            .largest
            .iter()
            .chain(&r.temporary)
            .filter(|e| e.can_recycle && self.selection.contains(&e.path) && seen.insert(&e.path))
            .cloned()
            .collect();
        out.sort_by(|a, b| b.size.cmp(&a.size));
        out
    }

    fn selection_totals(&self) -> (usize, u64) {
        let Some(r) = &self.result else { return (0, 0) };
        let mut seen = HashSet::new();
        r.largest
            .iter()
            .chain(&r.temporary)
            .filter(|e| self.selection.contains(&e.path) && seen.insert(&e.path))
            .fold((0, 0), |(n, b), e| (n + 1, b + e.size))
    }

    fn refresh_cache(&mut self) {
        let key = (
            self.view,
            self.search.trim().to_lowercase(),
            self.sort,
            self.descending,
            self.generation,
        );
        if self.cache_key.as_ref() == Some(&key) {
            return;
        }
        let (sort, desc, needle) = (self.sort, self.descending, &key.1);
        let mut idx: Vec<usize> = Vec::new();
        if let Some(r) = &self.result {
            if self.view == View::Folders {
                let v = &r.folders;
                idx = (0..v.len())
                    .filter(|&i| matches(&v[i].path, needle))
                    .collect();
                idx.sort_by(|&a, &b| {
                    let o = match sort {
                        SortKey::Size => v[a].size.cmp(&v[b].size),
                        SortKey::Name => lower_name(&v[a].path).cmp(&lower_name(&v[b].path)),
                        SortKey::Secondary => v[a].files.cmp(&v[b].files),
                    };
                    if desc { o.reverse() } else { o }
                });
            } else {
                let v = files_for(&self.result, self.view);
                idx = (0..v.len())
                    .filter(|&i| matches(&v[i].path, needle))
                    .collect();
                idx.sort_by(|&a, &b| {
                    let o = match sort {
                        SortKey::Size => v[a].size.cmp(&v[b].size),
                        SortKey::Name => lower_name(&v[a].path).cmp(&lower_name(&v[b].path)),
                        SortKey::Secondary => v[a].modified.cmp(&v[b].modified),
                    };
                    if desc { o.reverse() } else { o }
                });
            }
        }
        self.cache = idx;
        self.cache_key = Some(key);
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        let (open, esc, f5) = ctx.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::O),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::F5),
            )
        });
        if self.review.is_some() {
            if esc && self.recycle.is_none() {
                self.review = None;
            }
            return;
        }
        if open {
            self.choose_folder();
        }
        if f5 && !self.busy() {
            self.start_scan(self.root.clone(), false);
        }
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Scan(path) => self.start_scan(path, false),
            Action::TempScan => self.start_scan(std::env::temp_dir(), true),
            Action::ChooseFolder => self.choose_folder(),
            Action::Stop => {
                if let Some(job) = &mut self.scan {
                    job.cancel.store(true, Ordering::SeqCst);
                    job.stopping = true;
                }
            }
            Action::Reveal(path) => {
                if let Err(e) = cleanup::reveal(&path) {
                    self.error = Some(format!("Couldn't open File Explorer: {e}"));
                }
            }
            Action::Copy(text) => {
                ctx.copy_text(text);
                self.notice = Some(("Path copied to the clipboard.".to_owned(), Instant::now()));
            }
            Action::Toggle(path, on) if self.recycle.is_none() => {
                if on {
                    self.selection.insert(path);
                } else {
                    self.selection.remove(&path);
                }
            }
            Action::Toggle(..) => {}
            Action::SetView(view) => self.view = view,
            Action::Sort(key) => {
                if self.sort == key {
                    self.descending = !self.descending;
                } else {
                    self.sort = key;
                    self.descending = key != SortKey::Name;
                }
            }
            Action::SelectShown if self.recycle.is_none() => {
                let files = files_for(&self.result, self.view);
                for &i in &self.cache {
                    if let Some(e) = files.get(i).filter(|e| e.can_recycle) {
                        self.selection.insert(e.path.clone());
                    }
                }
            }
            Action::SelectShown => {}
            Action::ClearSelection if self.recycle.is_none() => self.selection.clear(),
            Action::ClearSelection => {}
            Action::Review => {
                if !self.busy() && !self.selection.is_empty() {
                    self.review = Some(self.selected_entries());
                }
            }
            Action::RefreshDrives => self.drives = scanner::drives(),
            Action::Export => self.export(),
            Action::OpenBin => {
                if let Err(e) = cleanup::open_recycle_bin() {
                    self.error = Some(format!("Couldn't open the Recycle Bin: {e}"));
                }
            }
            Action::DismissError => self.error = None,
            Action::DismissReport => self.report = None,
        }
    }

    // ---------- Sidebar ----------

    fn sidebar(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        egui::SidePanel::left("nav")
            .exact_width(244.0)
            .resizable(false)
            .frame(Frame::new().fill(NAVY).inner_margin(Margin::symmetric(16, 24)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                    let painter = ui.painter();
                    painter.circle_filled(rect.center(), 16.0, TEAL);
                    painter.circle_stroke(rect.center(), 7.5, Stroke::new(2.5_f32, Color32::WHITE));
                    painter.circle_filled(rect.center() + vec2(7.0, -7.0), 3.0, Color32::WHITE);
                    ui.label(RichText::new("Clearspace").font(semibold(21.0)).color(Color32::WHITE));
                });
                ui.label(RichText::new("Disk space, made clear").size(12.5).color(NAVY_MUTED));
                ui.add_space(28.0);

                for view in View::ALL {
                    let badge = self.result.as_ref().and_then(|r| match view {
                        View::Overview => None,
                        View::Largest => Some(r.largest.len()),
                        View::Temporary => Some(r.temporary.len()),
                        View::Folders => Some(r.folders.len()),
                    });
                    if nav_item(ui, view.title(), badge, self.view == view).clicked() {
                        actions.push(Action::SetView(view));
                    }
                    ui.add_space(2.0);
                }

                ui.add_space(28.0);
                ui.label(RichText::new("CURRENT SCAN ROOT").size(11.0).color(NAVY_MUTED));
                ui.add_space(2.0);
                ui.add(Label::new(RichText::new(display_path(&self.root)).color(Color32::WHITE).size(13.5)).wrap());
                let status = match (&self.scan, &self.result) {
                    (Some(_), _) => "Scanning…".to_owned(),
                    (None, Some(r)) if r.root == self.root => {
                        let tag = if r.cancelled { " · partial" } else { "" };
                        format!("{} files · {}{tag}", count(r.progress.files), format_bytes(r.progress.bytes))
                    }
                    _ => "Not scanned yet".to_owned(),
                };
                ui.label(RichText::new(status).size(12.0).color(NAVY_TEXT));

                ui.add_space(24.0);
                Frame::new()
                    .fill(NAVY_HOVER)
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.label(RichText::new("Private & careful").font(semibold(13.5)).color(Color32::WHITE));
                        ui.add_space(2.0);
                        ui.add(
                            Label::new(
                                RichText::new(
                                    "Everything stays on this PC. Scans are read-only. Files only move to the \
                                     Recycle Bin after you review and confirm them, and folders are never removed.",
                                )
                                .size(12.0)
                                .color(NAVY_TEXT),
                            )
                            .wrap(),
                        );
                    });
                ui.add_space(12.0);
                let bin = Button::new(RichText::new("Open Recycle Bin").color(Color32::WHITE))
                    .fill(NAVY_HI)
                    .min_size(vec2(ui.available_width(), 32.0));
                if ui.add(bin).clicked() {
                    actions.push(Action::OpenBin);
                }
                ui.add_space(10.0);
                ui.label(
                    RichText::new("\u{00a9} 2026 windows-apps.co.uk")
                        .size(11.5)
                        .color(NAVY_MUTED),
                );
            });
    }

    fn selection_bar(&self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let (n, bytes) = self.selection_totals();
        egui::TopBottomPanel::bottom("selection")
            .frame(
                Frame::new()
                    .fill(CARD)
                    .stroke(Stroke::new(1.0_f32, BORDER))
                    .inner_margin(Margin::symmetric(28, 12)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("{n} file{} selected", plural(n)))
                            .font(semibold(15.0))
                            .color(TEXT),
                    );
                    ui.label(RichText::new(format!("{} total", format_bytes(bytes))).color(MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let enabled = !self.busy();
                        let review = primary(&format!("Review selected ({n})"));
                        if ui
                            .add_enabled(enabled, review)
                            .on_disabled_hover_text("Wait for the current job to finish")
                            .clicked()
                        {
                            actions.push(Action::Review);
                        }
                        if ui
                            .add_enabled(self.recycle.is_none(), Button::new("Clear selection"))
                            .clicked()
                        {
                            actions.push(Action::ClearSelection);
                        }
                    });
                });
            });
    }

    // ---------- Main content ----------

    fn central(&mut self, ctx: &egui::Context, actions: &mut Vec<Action>) {
        let frame = Frame::new().fill(BG).inner_margin(Margin {
            left: 34,
            right: 34,
            top: 28,
            bottom: 20,
        });
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            self.header(ui, actions);
            self.banners(ui, actions);
            if self.scan.is_some() {
                self.progress_card(ui, actions);
                ui.add_space(14.0);
            }
            match self.view {
                View::Overview => {
                    ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.overview(ui, actions));
                }
                _ => self.list_view(ui, actions),
            }
        });
    }

    fn header(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        ui.label(
            RichText::new(self.view.title())
                .font(semibold(30.0))
                .color(TEXT),
        );
        ui.add(
            Label::new(
                RichText::new(self.view.description())
                    .size(14.5)
                    .color(MUTED),
            )
            .wrap(),
        );
        ui.add_space(14.0);
        let idle = !self.busy();
        ui.horizontal_wrapped(|ui| {
            Frame::new()
                .fill(CARD)
                .stroke(Stroke::new(1.0_f32, BORDER))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.label(RichText::new(display_path(&self.root)).color(TEXT));
                });
            if ui
                .add_enabled(idle, primary("Scan"))
                .on_hover_text("Scan this location (F5)")
                .clicked()
            {
                actions.push(Action::Scan(self.root.clone()));
            }
            if ui
                .add_enabled(idle, Button::new("Choose folder…"))
                .on_hover_text("Ctrl+O")
                .clicked()
            {
                actions.push(Action::ChooseFolder);
            }
            let parent = self.root.parent().map(Path::to_path_buf);
            if ui
                .add_enabled(idle && parent.is_some(), Button::new("↑ Parent"))
                .on_hover_text("Scan the parent folder")
                .clicked()
            {
                if let Some(p) = parent {
                    actions.push(Action::Scan(p));
                }
            }
            let temp_hint = format!(
                "Scan {} — only files older than 24 hours are listed",
                std::env::temp_dir().display()
            );
            if ui
                .add_enabled(idle, Button::new("Quick scan temp files"))
                .on_hover_text(temp_hint)
                .clicked()
            {
                actions.push(Action::TempScan);
            }
            if ui.button("Refresh drives").clicked() {
                actions.push(Action::RefreshDrives);
            }
            if ui
                .add_enabled(self.result.is_some() && idle, Button::new("Export JSON…"))
                .clicked()
            {
                actions.push(Action::Export);
            }
        });
        ui.add_space(14.0);
    }

    fn banners(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if let Some(err) = &self.error {
            banner(ui, DANGER_SOFT, |ui| {
                ui.add(Label::new(RichText::new(err).color(DANGER)).wrap());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Dismiss").clicked() {
                        actions.push(Action::DismissError);
                    }
                });
            });
        }
        if let Some((text, at)) = &self.notice {
            if at.elapsed() < Duration::from_secs(4) {
                banner(ui, TEAL_SOFT, |ui| {
                    ui.label(RichText::new(text).color(TEAL_DARK));
                });
            }
        }
        if let Some(report) = &self.report {
            let n = report.succeeded.len();
            let fill = if report.failures.is_empty() {
                TEAL_SOFT
            } else {
                DANGER_SOFT
            };
            Frame::new()
                .fill(fill)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let title = if n == 0 {
                        "No files were moved to the Recycle Bin".to_owned()
                    } else {
                        format!("Moved {n} file{} ({}) to the Recycle Bin", plural(n), format_bytes(report.bytes))
                    };
                    ui.label(RichText::new(title).font(semibold(16.0)).color(TEXT));
                    if n > 0 {
                        ui.label(RichText::new("This space is not freed until you empty the Recycle Bin in Windows. Until then, you can restore any of these files.").color(MUTED));
                    }
                    if !report.failures.is_empty() {
                        ui.add_space(4.0);
                        let k = report.failures.len();
                        ui.label(RichText::new(format!("{k} file{} could not be moved and were left in place:", plural(k))).color(DANGER).strong());
                        ScrollArea::vertical().id_salt("failures").max_height(120.0).show(ui, |ui| {
                            for (path, reason) in &report.failures {
                                ui.add(Label::new(RichText::new(format!("{} — {reason}", path.display())).size(12.5).color(TEXT)).wrap());
                            }
                        });
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Open Recycle Bin").clicked() {
                            actions.push(Action::OpenBin);
                        }
                        if ui.button("Dismiss").clicked() {
                            actions.push(Action::DismissReport);
                        }
                    });
                });
            ui.add_space(12.0);
        }
    }

    fn progress_card(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let Some(job) = &self.scan else { return };
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(24.0).color(TEAL));
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    let title = if job.stopping {
                        "Stopping — keeping what was found so far…"
                    } else if job.temp {
                        "Scanning temporary files…"
                    } else {
                        "Scanning…"
                    };
                    ui.label(RichText::new(title).font(semibold(16.0)).color(TEXT));
                    ui.label(RichText::new(display_path(&job.root)).color(MUTED));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!job.stopping, Button::new("Stop")).clicked() {
                        actions.push(Action::Stop);
                    }
                    ui.label(
                        RichText::new(format!("{}s", job.started.elapsed().as_secs())).color(MUTED),
                    );
                });
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                stat(ui, "Files scanned", count(job.progress.files));
                stat(ui, "Size found", format_bytes(job.progress.bytes));
                stat(ui, "Skipped entries", count(job.progress.skipped));
            });
            ui.add(
                Label::new(
                    RichText::new(display_path(Path::new(&job.progress.current)))
                        .size(12.0)
                        .color(MUTED),
                )
                .truncate(),
            );
        });
    }

    fn empty_state(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            if self.scan.is_some() {
                ui.label(RichText::new("Results will appear here when the scan finishes.").font(semibold(17.0)).color(TEXT));
                return;
            }
            ui.label(RichText::new("Nothing scanned yet").font(semibold(18.0)).color(TEXT));
            ui.label(RichText::new("Clearspace doesn't look at anything until you ask. Scan a drive or a folder to see what is taking up space.").color(MUTED));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let idle = !self.busy();
                if ui.add_enabled(idle, primary(&format!("Scan {}", self.root.display()))).clicked() {
                    actions.push(Action::Scan(self.root.clone()));
                }
                if ui.add_enabled(idle, Button::new("Choose folder…")).clicked() {
                    actions.push(Action::ChooseFolder);
                }
                if ui.add_enabled(idle, Button::new("Quick scan temp files")).clicked() {
                    actions.push(Action::TempScan);
                }
            });
        });
    }

    fn overview(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        section_title(ui, "Drives");
        self.drive_cards(ui, actions);
        ui.add_space(20.0);
        let Some(r) = &self.result else {
            self.empty_state(ui, actions);
            return;
        };
        let busy = self.busy();

        card().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("Last scan").font(semibold(17.0)).color(TEXT));
                if r.cancelled {
                    pill(ui, "Partial — stopped early", AMBER, Color32::from_rgb(253, 243, 228));
                } else {
                    pill(ui, "Complete", TEAL_DARK, TEAL_SOFT);
                }
            });
            ui.label(RichText::new(display_path(&r.root)).color(MUTED));
            ui.add_space(8.0);
            let temp_bytes: u64 = r.temporary.iter().map(|e| e.size).sum();
            ui.horizontal_wrapped(|ui| {
                stat(ui, "Files scanned", count(r.progress.files));
                stat(ui, "Total size", format_bytes(r.progress.bytes));
                stat(ui, "Old temporary files", format!("{} · {}", count(r.temporary.len() as u64), format_bytes(temp_bytes)));
                stat(ui, "Skipped", count(r.progress.skipped));
                stat(ui, "Duration", format!("{:.1} s", r.elapsed_seconds));
            });
            if r.progress.skipped > 0 {
                ui.label(RichText::new("Protected, inaccessible, linked and cloud entries are skipped and excluded from these logical file totals.").size(12.5).color(MUTED));
            }
        });
        ui.add_space(16.0);

        ui.columns(2, |cols| {
            card().show(&mut cols[0], |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_title(ui, "Top folders");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("View all").clicked() {
                            actions.push(Action::SetView(View::Folders));
                        }
                    });
                });
                if r.folders.is_empty() {
                    ui.label(RichText::new("No folders recorded.").color(MUTED));
                }
                for f in r.folders.iter().take(8) {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format_bytes(f.size))
                                    .font(semibold(13.5))
                                    .color(TEXT),
                            );
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let resp = ui
                                    .add(
                                        Label::new(
                                            RichText::new(file_name(&f.path)).color(TEAL_DARK),
                                        )
                                        .truncate()
                                        .sense(Sense::click()),
                                    )
                                    .on_hover_text(format!(
                                        "{}\nClick to scan this folder",
                                        f.path.display()
                                    ));
                                if resp.clicked() && !busy {
                                    actions.push(Action::Scan(f.path.clone()));
                                }
                                resp.context_menu(|ui| folder_menu(ui, f, busy, actions));
                            });
                        });
                    });
                    let width = ui.available_width();
                    meter(ui, share(f.size, r.progress.bytes), width, 5.0, TEAL);
                    ui.add_space(4.0);
                }
            });
            card().show(&mut cols[1], |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    section_title(ui, "Biggest files");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("View all").clicked() {
                            actions.push(Action::SetView(View::Largest));
                        }
                    });
                });
                if r.largest.is_empty() {
                    ui.label(RichText::new("No files recorded.").color(MUTED));
                }
                let mut top: Vec<&FileEntry> = r.largest.iter().collect();
                top.sort_by(|a, b| b.size.cmp(&a.size));
                for e in top.into_iter().take(8) {
                    ui.horizontal(|ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.small_button("Reveal").clicked() {
                                actions.push(Action::Reveal(e.path.clone()));
                            }
                            ui.label(
                                RichText::new(format_bytes(e.size))
                                    .font(semibold(13.5))
                                    .color(TEXT),
                            );
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                let selected = self.selection.contains(&e.path);
                                let resp = ui
                                    .add(
                                        Label::new(RichText::new(file_name(&e.path)).color(TEXT))
                                            .truncate()
                                            .sense(Sense::click()),
                                    )
                                    .on_hover_text(display_path(&e.path));
                                resp.context_menu(|ui| {
                                    file_menu(
                                        ui,
                                        e,
                                        selected,
                                        self.recycle.is_some(),
                                        busy,
                                        actions,
                                    )
                                });
                            });
                        });
                    });
                }
            });
        });
    }

    fn drive_cards(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if self.drives.is_empty() {
            ui.label(RichText::new("No drives detected. Try Refresh drives.").color(MUTED));
            return;
        }
        let idle = !self.busy();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(14.0, 14.0);
            for d in &self.drives {
                let used = d.total.saturating_sub(d.available);
                let frac = share(used, d.total);
                let active = display_path(&self.root)
                    .to_lowercase()
                    .starts_with(&display_path(&d.mount).to_lowercase());
                let stroke = if active {
                    Stroke::new(1.5_f32, TEAL)
                } else {
                    Stroke::new(1.0_f32, BORDER)
                };
                card().stroke(stroke).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(250.0);
                        ui.spacing_mut().item_spacing = vec2(8.0, 6.0);
                        ui.horizontal(|ui| {
                            let (rect, _) =
                                ui.allocate_exact_size(vec2(30.0, 30.0), Sense::hover());
                            let painter = ui.painter();
                            painter.rect_filled(rect, CornerRadius::same(8), TEAL_SOFT);
                            painter.rect_filled(
                                Rect::from_center_size(rect.center(), vec2(16.0, 9.0)),
                                CornerRadius::same(2),
                                TEAL,
                            );
                            painter.circle_filled(
                                rect.center() + vec2(4.5, 0.0),
                                1.5,
                                Color32::WHITE,
                            );
                            ui.vertical(|ui| {
                                let name = if d.name.trim().is_empty() {
                                    "Local Disk"
                                } else {
                                    d.name.as_str()
                                };
                                ui.add(
                                    Label::new(
                                        RichText::new(name).font(semibold(14.5)).color(TEXT),
                                    )
                                    .truncate(),
                                );
                                ui.label(
                                    RichText::new(d.mount.display().to_string())
                                        .size(12.0)
                                        .color(MUTED),
                                );
                            });
                        });
                        ui.add_space(4.0);
                        meter(ui, frac, 250.0, 8.0, if frac > 0.9 { AMBER } else { TEAL });
                        ui.label(
                            RichText::new(format!(
                                "{} free of {}",
                                format_bytes(d.available),
                                format_bytes(d.total)
                            ))
                            .font(semibold(13.5))
                            .color(TEXT),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{:.0}% used", frac * 100.0))
                                    .size(12.5)
                                    .color(MUTED),
                            );
                            ui.add_space((ui.available_width() - 106.0).max(8.0));
                            if ui.add_enabled(idle, Button::new("Scan drive")).clicked() {
                                actions.push(Action::Scan(d.mount.clone()));
                            }
                        });
                    });
                });
            }
        });
    }

    fn list_view(&mut self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        if self.view == View::Temporary {
            banner(ui, TEAL_SOFT, |ui| {
                let text = format!(
                    "Quick scan checks {} for files last modified over 24 hours ago. Review them carefully: older files may still be needed.",
                    std::env::temp_dir().display()
                );
                ui.add(Label::new(RichText::new(text).color(TEAL_DARK)).wrap());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(!self.busy(), Button::new("Quick scan temp files"))
                        .clicked()
                    {
                        actions.push(Action::TempScan);
                    }
                });
            });
        }
        let Some(r) = &self.result else {
            self.empty_state(ui, actions);
            return;
        };
        let total = if self.view == View::Folders {
            r.folders.len()
        } else {
            files_for(&self.result, self.view).len()
        };
        self.refresh_cache();
        ui.horizontal(|ui| {
            let hint = if self.view == View::Folders {
                "Filter folders by name or path…"
            } else {
                "Filter files by name or path…"
            };
            ui.add(
                TextEdit::singleline(&mut self.search)
                    .hint_text(hint)
                    .desired_width(340.0),
            );
            if !self.search.is_empty() && ui.button("Clear").clicked() {
                self.search.clear();
            }
            ui.label(
                RichText::new(format!(
                    "{} of {} shown",
                    count(self.cache.len() as u64),
                    count(total as u64)
                ))
                .color(MUTED),
            );
            if self.view != View::Folders {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let btn = Button::new("Select all shown");
                    if ui
                        .add_enabled(self.recycle.is_none(), btn)
                        .on_hover_text("Selects shown files that are allowed to be recycled")
                        .clicked()
                    {
                        actions.push(Action::SelectShown);
                    }
                });
            }
        });
        self.refresh_cache();
        ui.add_space(8.0);
        let note = match self.view {
            View::Largest => {
                "Up to 3,000 largest files are shown. File sizes can differ from the space allocated on disk."
            }
            View::Temporary => {
                "Up to 10,000 old temporary files are shown. Age alone does not mean a file is unnecessary."
            }
            _ => "Folder totals include scanned descendants and exclude skipped entries.",
        };
        ui.label(RichText::new(note).size(12.0).color(MUTED));
        ui.add_space(6.0);
        self.list_card(ui, actions);
    }

    fn list_card(&self, ui: &mut egui::Ui, actions: &mut Vec<Action>) {
        let Some(r) = &self.result else { return };
        let folders = self.view == View::Folders;
        let files = files_for(&self.result, self.view);
        let (busy, recycling) = (self.busy(), self.recycle.is_some());
        card().inner_margin(Margin::same(10)).show(ui, |ui| {
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let cols = columns(rect.shrink2(vec2(8.0, 0.0)));
            let second = if folders { "Files" } else { "Modified" };
            for (c, label, key) in [
                (1, "Name", SortKey::Name),
                (2, second, SortKey::Secondary),
                (3, "Size", SortKey::Size),
            ] {
                let arrow = if self.sort == key {
                    if self.descending { "  ↓" } else { "  ↑" }
                } else {
                    ""
                };
                let layout = if c == 3 {
                    Layout::right_to_left(Align::Center)
                } else {
                    Layout::left_to_right(Align::Center)
                };
                let mut cu = cell(ui, cols[c], layout, ("head", c));
                let text = RichText::new(format!("{label}{arrow}"))
                    .size(12.5)
                    .color(if arrow.is_empty() { MUTED } else { TEAL_DARK });
                if cu.add(Button::new(text).frame(false)).clicked() {
                    actions.push(Action::Sort(key));
                }
            }
            ui.separator();
            if self.cache.is_empty() {
                ui.add_space(24.0);
                ui.vertical_centered(|ui| {
                    let msg = if self.search.trim().is_empty() {
                        "Nothing to show from this scan."
                    } else {
                        "No matches for this filter."
                    };
                    ui.label(RichText::new(msg).color(MUTED));
                });
                return;
            }
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_rows(ui, ROW_H, self.cache.len(), |ui, range| {
                    for i in range {
                        let idx = self.cache[i];
                        if folders {
                            if let Some(f) = r.folders.get(idx) {
                                folder_row(ui, f, r.progress.bytes, i, busy, actions);
                            }
                        } else if let Some(e) = files.get(idx) {
                            file_row(
                                ui,
                                e,
                                self.selection.contains(&e.path),
                                i,
                                busy,
                                recycling,
                                actions,
                            );
                        }
                    }
                });
        });
    }

    fn review_dialog(&mut self, ctx: &egui::Context) {
        let recycling = self.recycle.is_some();
        let Some(items) = &self.review else { return };
        let n = items.len();
        let total: u64 = items.iter().map(|e| e.size).sum();
        let (mut cancel, mut confirm) = (false, false);
        let modal = egui::Modal::new(egui::Id::new("review")).frame(card().inner_margin(Margin::same(26))).show(ctx, |ui| {
            ui.set_width(720.0);
            ui.label(RichText::new("Review files before recycling").font(semibold(22.0)).color(TEXT));
            ui.label(RichText::new(format!("{n} file{} · {} in total. Check every path below.", plural(n), format_bytes(total))).color(MUTED));
            ui.add_space(8.0);
            banner(ui, TEAL_SOFT, |ui| {
                ui.add(Label::new(RichText::new(
                    "These files will be moved to the Windows Recycle Bin, not permanently deleted. Moving them does not free \
                     disk space — space is only freed when you empty the Recycle Bin in Windows. Until then you can restore them.",
                ).color(TEAL_DARK)).wrap());
            });
            Frame::new().fill(STRIPE).stroke(Stroke::new(1.0_f32, BORDER)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::same(10)).show(ui, |ui| {
                ScrollArea::vertical().id_salt("review_list").max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                    for e in items {
                        ui.label(RichText::new(format_bytes(e.size)).font(semibold(12.5)).color(TEAL_DARK));
                        ui.add(Label::new(RichText::new(display_path(&e.path)).monospace().size(12.5).color(TEXT)).wrap());
                        ui.separator();
                    }
                });
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if recycling {
                    ui.add(egui::Spinner::new().size(18.0).color(TEAL));
                    ui.label(RichText::new("Moving files to the Recycle Bin…").color(MUTED));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let label = format!("Move {n} file{} to Recycle Bin", plural(n));
                    let go = Button::new(RichText::new(label).font(semibold(14.0)).color(Color32::WHITE)).fill(DANGER);
                    if ui.add_enabled(!recycling && n > 0, go).clicked() {
                        confirm = true;
                    }
                    if ui.add_enabled(!recycling, Button::new("Cancel")).clicked() {
                        cancel = true;
                    }
                });
            });
        });
        if confirm {
            self.start_recycle();
        } else if (cancel || modal.should_close()) && self.recycle.is_none() {
            self.review = None;
        }
    }
}

impl eframe::App for ClearspaceApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.recycle.is_some() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            if let Some(job) = &self.scan {
                job.cancel.store(true, Ordering::SeqCst);
            }
        }
        self.shortcuts(ctx);

        let mut actions = Vec::new();
        self.sidebar(ctx, &mut actions);
        if !self.selection.is_empty() {
            self.selection_bar(ctx, &mut actions);
        }
        self.central(ctx, &mut actions);
        if self.review.is_some() {
            self.review_dialog(ctx);
        }
        for action in actions {
            self.apply(ctx, action);
        }

        if self.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self
            .notice
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() < Duration::from_secs(4))
        {
            ctx.request_repaint_after(Duration::from_millis(500));
        }
    }
}

impl Drop for ClearspaceApp {
    fn drop(&mut self) {
        if let Some(job) = &self.scan {
            job.cancel.store(true, Ordering::SeqCst);
        }
    }
}

// ---------- Rows ----------

fn file_row(
    ui: &mut egui::Ui,
    e: &FileEntry,
    selected: bool,
    i: usize,
    busy: bool,
    recycling: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let bg = if selected {
        TEAL_SOFT
    } else if resp.hovered() {
        HOVER
    } else if i % 2 == 1 {
        STRIPE
    } else {
        CARD
    };
    ui.painter()
        .rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(8), bg);
    let cols = columns(rect.shrink2(vec2(8.0, 0.0)));

    let mut c = cell(
        ui,
        cols[0],
        Layout::left_to_right(Align::Center),
        ("chk", i),
    );
    if e.can_recycle {
        let mut checked = selected;
        if c.add_enabled(!recycling, Checkbox::without_text(&mut checked))
            .changed()
        {
            actions.push(Action::Toggle(e.path.clone(), checked));
        }
    } else {
        c.label(RichText::new("–").color(MUTED))
            .on_hover_text("Protected location — Clearspace won't recycle this file");
    }

    name_cell(
        ui,
        cols[1],
        i,
        &file_name(&e.path),
        &parent_str(&e.path),
        &e.path,
    );

    let mut m = cell(
        ui,
        cols[2],
        Layout::left_to_right(Align::Center),
        ("mod", i),
    );
    let tag = if e.temporary { " · temp" } else { "" };
    m.label(
        RichText::new(format!("{}{tag}", age(e.modified)))
            .size(12.5)
            .color(MUTED),
    );

    let mut s = cell(
        ui,
        cols[3],
        Layout::right_to_left(Align::Center),
        ("size", i),
    );
    s.label(
        RichText::new(format_bytes(e.size))
            .font(semibold(14.0))
            .color(TEXT),
    );

    let mut a = cell(
        ui,
        cols[4],
        Layout::right_to_left(Align::Center),
        ("act", i),
    );
    if a.small_button("Copy")
        .on_hover_text("Copy full path")
        .clicked()
    {
        actions.push(Action::Copy(display_path(&e.path)));
    }
    if a.small_button("Reveal")
        .on_hover_text("Show in File Explorer")
        .clicked()
    {
        actions.push(Action::Reveal(e.path.clone()));
    }

    if resp.double_clicked() {
        actions.push(Action::Reveal(e.path.clone()));
    }
    resp.context_menu(|ui| file_menu(ui, e, selected, recycling, busy, actions));
}

fn folder_row(
    ui: &mut egui::Ui,
    f: &FolderUsage,
    total: u64,
    i: usize,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::click());
    let bg = if resp.hovered() {
        HOVER
    } else if i % 2 == 1 {
        STRIPE
    } else {
        CARD
    };
    let painter = ui.painter();
    painter.rect_filled(rect.shrink2(vec2(0.0, 1.0)), CornerRadius::same(8), bg);
    let cols = columns(rect.shrink2(vec2(8.0, 0.0)));
    let icon = Rect::from_center_size(cols[0].center(), vec2(16.0, 12.0));
    painter.rect_filled(icon, CornerRadius::same(2), TEAL);
    painter.rect_filled(
        Rect::from_min_size(icon.min - vec2(0.0, 3.0), vec2(7.0, 4.0)),
        CornerRadius::same(1),
        TEAL,
    );
    let frac = share(f.size, total);
    let bar = Rect::from_min_size(
        pos2(cols[1].min.x, rect.max.y - 5.0),
        vec2(cols[1].width() * frac, 3.0),
    );
    painter.rect_filled(bar, CornerRadius::same(1), TEAL.gamma_multiply(0.55));

    name_cell(
        ui,
        cols[1],
        i,
        &file_name(&f.path),
        &parent_str(&f.path),
        &f.path,
    );

    let mut m = cell(
        ui,
        cols[2],
        Layout::left_to_right(Align::Center),
        ("files", i),
    );
    m.label(
        RichText::new(format!("{} files", count(f.files)))
            .size(12.5)
            .color(MUTED),
    );

    let mut s = cell(ui, cols[3], Layout::top_down(Align::Max), ("size", i));
    s.spacing_mut().item_spacing.y = 0.0;
    s.add_space(6.0);
    s.label(
        RichText::new(format_bytes(f.size))
            .font(semibold(14.0))
            .color(TEXT),
    );
    s.label(
        RichText::new(format!("{:.1}% of scan", frac * 100.0))
            .size(11.5)
            .color(MUTED),
    );

    let mut a = cell(
        ui,
        cols[4],
        Layout::right_to_left(Align::Center),
        ("act", i),
    );
    if a.add_enabled(!busy, Button::new("Open").small())
        .on_hover_text("Scan this folder")
        .clicked()
    {
        actions.push(Action::Scan(f.path.clone()));
    }
    if a.small_button("Reveal").clicked() {
        actions.push(Action::Reveal(f.path.clone()));
    }

    if resp.double_clicked() && !busy {
        actions.push(Action::Scan(f.path.clone()));
    }
    resp.context_menu(|ui| folder_menu(ui, f, busy, actions));
}

fn name_cell(ui: &mut egui::Ui, rect: Rect, i: usize, name: &str, sub: &str, full: &Path) {
    let mut n = cell(ui, rect, Layout::top_down(Align::Min), ("name", i));
    n.spacing_mut().item_spacing.y = 1.0;
    n.add_space(6.0);
    n.add(Label::new(RichText::new(name).size(14.0).color(TEXT)).truncate())
        .on_hover_text(full.display().to_string());
    n.add(Label::new(RichText::new(sub).size(11.5).color(MUTED)).truncate());
}

fn file_menu(
    ui: &mut egui::Ui,
    e: &FileEntry,
    selected: bool,
    recycling: bool,
    busy: bool,
    actions: &mut Vec<Action>,
) {
    if ui.button("Reveal in Explorer").clicked() {
        actions.push(Action::Reveal(e.path.clone()));
        ui.close();
    }
    if ui.button("Copy path").clicked() {
        actions.push(Action::Copy(display_path(&e.path)));
        ui.close();
    }
    if let Some(parent) = e.path.parent() {
        if ui
            .add_enabled(!busy, Button::new("Scan containing folder"))
            .clicked()
        {
            actions.push(Action::Scan(parent.to_path_buf()));
            ui.close();
        }
    }
    ui.separator();
    if e.can_recycle {
        let label = if selected {
            "Remove from selection"
        } else {
            "Add to selection"
        };
        if ui.add_enabled(!recycling, Button::new(label)).clicked() {
            actions.push(Action::Toggle(e.path.clone(), !selected));
            ui.close();
        }
    } else {
        ui.label(
            RichText::new("Protected — can't be recycled")
                .size(12.0)
                .color(MUTED),
        );
    }
}

fn folder_menu(ui: &mut egui::Ui, f: &FolderUsage, busy: bool, actions: &mut Vec<Action>) {
    if ui
        .add_enabled(!busy, Button::new("Scan this folder"))
        .clicked()
    {
        actions.push(Action::Scan(f.path.clone()));
        ui.close();
    }
    if ui.button("Reveal in Explorer").clicked() {
        actions.push(Action::Reveal(f.path.clone()));
        ui.close();
    }
    if ui.button("Copy path").clicked() {
        actions.push(Action::Copy(display_path(&f.path)));
        ui.close();
    }
}

// ---------- Helpers ----------

fn columns(rect: Rect) -> [Rect; 5] {
    let (top, bottom) = (rect.min.y, rect.max.y);
    let span = |x0: f32, x1: f32| Rect::from_min_max(pos2(x0, top), pos2(x1, bottom));
    let actions_x = rect.max.x - 132.0;
    let size_x = actions_x - 110.0;
    let second_x = size_x - 120.0;
    let check = span(rect.min.x, rect.min.x + 32.0);
    [
        check,
        span(check.max.x, second_x - 14.0),
        span(second_x, size_x),
        span(size_x, actions_x - 8.0),
        span(actions_x, rect.max.x),
    ]
}

fn cell(ui: &mut egui::Ui, rect: Rect, layout: Layout, salt: impl std::hash::Hash) -> egui::Ui {
    ui.new_child(UiBuilder::new().max_rect(rect).layout(layout).id_salt(salt))
}

fn files_for(result: &Option<ScanResult>, view: View) -> &[FileEntry] {
    match (result, view) {
        (Some(r), View::Temporary) => &r.temporary,
        (Some(r), _) => &r.largest,
        (None, _) => &[],
    }
}

fn matches(path: &Path, needle: &str) -> bool {
    needle.is_empty() || path.to_string_lossy().to_lowercase().contains(needle)
}

fn lower_name(path: &Path) -> String {
    file_name(path).to_lowercase()
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn parent_str(path: &Path) -> String {
    path.parent().map(display_path).unwrap_or_default()
}

fn share(part: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        (part as f64 / total as f64).clamp(0.0, 1.0) as f32
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn age(modified: Option<SystemTime>) -> String {
    let Some(secs) = modified
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|d| d.as_secs())
    else {
        return "—".to_owned();
    };
    const DAY: u64 = 86_400;
    match secs {
        s if s < 3_600 => "Within the hour".to_owned(),
        s if s < DAY => format!("{} h ago", s / 3_600),
        s if s < 2 * DAY => "Yesterday".to_owned(),
        s if s < 60 * DAY => format!("{} days ago", s / DAY),
        s if s < 730 * DAY => format!("{} months ago", s / (30 * DAY)),
        s => format!("{} years ago", s / (365 * DAY)),
    }
}

fn default_root() -> PathBuf {
    let d = PathBuf::from(r"D:\");
    if d.is_dir() {
        return d;
    }
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from(r"C:\"))
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else {
        text.strip_prefix("\\\\?\\").unwrap_or(&text).to_owned()
    }
}

fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

fn card() -> Frame {
    Frame::new()
        .fill(CARD)
        .stroke(Stroke::new(1.0_f32, BORDER))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::same(18))
}

fn banner(ui: &mut egui::Ui, fill: Color32, add: impl FnOnce(&mut egui::Ui)) {
    Frame::new()
        .fill(fill)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(add);
        });
    ui.add_space(10.0);
}

fn primary(text: &str) -> Button<'static> {
    Button::new(
        RichText::new(text)
            .font(semibold(14.0))
            .color(Color32::WHITE),
    )
    .fill(TEAL)
}

fn pill(ui: &mut egui::Ui, text: &str, fg: Color32, bg: Color32) {
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(fg));
        });
}

fn stat(ui: &mut egui::Ui, label: &str, value: String) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(RichText::new(label).size(12.0).color(MUTED));
        ui.label(RichText::new(value).font(semibold(19.0)).color(TEXT));
    });
    ui.add_space(30.0);
}

fn section_title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).font(semibold(16.5)).color(TEXT));
}

fn meter(ui: &mut egui::Ui, frac: f32, width: f32, height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let radius = CornerRadius::same((height / 2.0) as u8);
    ui.painter().rect_filled(rect, radius, TRACK);
    let mut fill = rect;
    fill.set_width(rect.width() * frac.clamp(0.0, 1.0));
    if fill.width() >= 1.0 {
        ui.painter().rect_filled(fill, radius, color);
    }
}

fn nav_item(
    ui: &mut egui::Ui,
    label: &str,
    badge: Option<usize>,
    selected: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::click());
    let fill = if selected {
        NAVY_HI
    } else if resp.hovered() {
        NAVY_HOVER
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(10), fill);
    if selected {
        painter.rect_filled(
            Rect::from_min_size(rect.min + vec2(0.0, 10.0), vec2(3.0, 20.0)),
            CornerRadius::same(2),
            TEAL,
        );
    }
    let (font, color) = if selected {
        (semibold(14.5), Color32::WHITE)
    } else {
        (FontId::proportional(14.5), NAVY_TEXT)
    };
    painter.text(
        rect.left_center() + vec2(16.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        font,
        color,
    );
    if let Some(n) = badge {
        painter.text(
            rect.right_center() - vec2(12.0, 0.0),
            Align2::RIGHT_CENTER,
            count(n as u64),
            FontId::proportional(12.0),
            NAVY_MUTED,
        );
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn setup_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut semibold_family = Vec::new();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf") {
        fonts.font_data.insert(
            "segoe-semibold".into(),
            Arc::new(egui::FontData::from_owned(bytes)),
        );
        semibold_family.push("segoe-semibold".to_owned());
    }
    let proportional = fonts.families.entry(FontFamily::Proportional).or_default();
    if let Ok(bytes) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe".into(), Arc::new(egui::FontData::from_owned(bytes)));
        proportional.insert(0, "segoe".to_owned());
    }
    semibold_family.extend(proportional.iter().cloned());
    fonts
        .families
        .insert(FontFamily::Name("semibold".into()), semibold_family);
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |style| {
        use egui::TextStyle;
        style.text_styles.insert(TextStyle::Heading, semibold(22.0));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.0));
        style
            .text_styles
            .insert(TextStyle::Button, FontId::proportional(14.0));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(12.0));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(13.0));
        style.spacing.item_spacing = vec2(8.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 6.0);
        style.spacing.interact_size.y = 30.0;

        let v = &mut style.visuals;
        v.panel_fill = BG;
        v.window_fill = CARD;
        v.window_stroke = Stroke::new(1.0_f32, BORDER);
        v.window_corner_radius = CornerRadius::same(14);
        v.menu_corner_radius = CornerRadius::same(10);
        v.extreme_bg_color = Color32::WHITE;
        v.faint_bg_color = STRIPE;
        v.selection.bg_fill = TEAL_SOFT;
        v.selection.stroke = Stroke::new(1.0_f32, TEAL_DARK);
        v.hyperlink_color = TEAL;
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
            &mut v.widgets.open,
        ] {
            w.corner_radius = CornerRadius::same(8);
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
        v.widgets.inactive.bg_fill = Color32::from_rgb(236, 232, 224);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(240, 236, 229);
        v.widgets.hovered.weak_bg_fill = Color32::from_rgb(229, 241, 238);
        v.widgets.hovered.bg_fill = Color32::from_rgb(229, 241, 238);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, TEAL);
        v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, TEXT);
        v.widgets.active.weak_bg_fill = TEAL_SOFT;
        v.widgets.active.bg_fill = TEAL_SOFT;
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, TEAL_DARK);
    });
}
