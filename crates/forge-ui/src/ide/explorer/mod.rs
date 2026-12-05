//! Lazy Explorer tree: filesystem rows, gitignore dimming, polling and git badges.

pub mod badges;
pub mod tree;
pub mod watch;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use egui::{Align2, CornerRadius, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, Ui, vec2};

use badges::GitBadge;
use tree::{DEFAULT_DIR_CAP, DirListing, ExplorerEntry, relative_key};
use watch::{ExplorerCommand, ExplorerUpdate, ExplorerWorker};

use crate::drive::AgentControl;
use crate::ide::agent_id::path_hex;
use crate::ide::paint;
use crate::theme::{Theme, font_medium, font_regular};

const POLL_INTERVAL: Duration = Duration::from_millis(1000);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExplorerAction {
    OpenFile(PathBuf),
    OpenFolder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum RowKind {
    Entry(ExplorerEntry),
    ShowMore { dir: PathBuf, hidden: usize },
}

#[derive(Clone, Debug)]
struct VisibleRow {
    kind: RowKind,
    depth: usize,
}

/// Explorer state. Directory bytes and git bytes arrive only through `ExplorerUpdate`;
/// rendering works from typed rows.
pub struct Explorer {
    root: Option<PathBuf>,
    worker: Option<ExplorerWorker>,
    updates: Option<Receiver<ExplorerUpdate>>,
    poll_interval: Duration,
    listings: BTreeMap<PathBuf, DirListing>,
    loading: BTreeSet<PathBuf>,
    expanded: BTreeSet<PathBuf>,
    show_more: BTreeSet<PathBuf>,
    badges: BTreeMap<String, GitBadge>,
    selected: Option<PathBuf>,
    watched_sent: BTreeSet<PathBuf>,
    row_rects: Vec<(PathBuf, Rect, bool)>,
}

impl Default for Explorer {
    fn default() -> Self {
        Self {
            root: None,
            worker: None,
            updates: None,
            poll_interval: POLL_INTERVAL,
            listings: BTreeMap::new(),
            loading: BTreeSet::new(),
            expanded: BTreeSet::new(),
            show_more: BTreeSet::new(),
            badges: BTreeMap::new(),
            selected: None,
            watched_sent: BTreeSet::new(),
            row_rects: Vec::new(),
        }
    }
}

impl Explorer {
    /// Use a shorter poll interval in tests. Must be called before `set_root`.
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Point the tree at a real project root and start its polling worker.
    pub fn set_root(&mut self, root: &Path, repaint: Option<egui::Context>) {
        if self.root.as_deref() == Some(root) {
            return;
        }
        self.clear();
        self.root = Some(root.to_path_buf());
        let (worker, updates) = ExplorerWorker::start(self.poll_interval, repaint);
        worker.send(ExplorerCommand::SetRoot(root.to_path_buf()));
        self.worker = Some(worker);
        self.updates = Some(updates);
        self.loading.insert(root.to_path_buf());
    }

    fn clear(&mut self) {
        self.worker = None;
        self.updates = None;
        self.listings.clear();
        self.loading.clear();
        self.expanded.clear();
        self.show_more.clear();
        self.badges.clear();
        self.selected = None;
        self.watched_sent.clear();
        self.row_rects.clear();
    }

    /// The canvas tree for screenshots. It is sample data, never filesystem state.
    pub fn load_sample(&mut self) {
        self.clear();
        let root = PathBuf::from("sample-project");
        self.root = Some(root.clone());
        let entry = |rel: &str, is_dir: bool, badge: Option<GitBadge>| ExplorerEntry {
            path: root.join(rel),
            name: Path::new(rel)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| rel.to_owned()),
            is_dir,
            ignored: false,
            badge,
        };
        let src = entry("src", true, None);
        let app = entry("src/app", true, None);
        let blog = entry("src/app/blog", true, None);
        let lib = entry("src/lib", true, None);
        let ui = entry("src/ui", true, None);
        let public = entry("public", true, None);
        let tests = entry("tests", true, None);
        self.listings.insert(
            root.clone(),
            DirListing {
                entries: vec![
                    src.clone(),
                    public,
                    tests,
                    entry("package.json", false, None),
                    entry("README.md", false, None),
                ],
                total_entries: 5,
                error: None,
            },
        );
        self.listings.insert(
            src.path.clone(),
            DirListing {
                entries: vec![app.clone(), lib.clone(), ui.clone()],
                total_entries: 3,
                error: None,
            },
        );
        self.listings.insert(
            app.path.clone(),
            DirListing {
                entries: vec![blog.clone()],
                total_entries: 1,
                error: None,
            },
        );
        self.listings.insert(
            blog.path.clone(),
            DirListing {
                entries: vec![
                    entry("src/app/blog/page.tsx", false, Some(GitBadge::Modified)),
                    entry("src/app/blog/layout.tsx", false, None),
                ],
                total_entries: 2,
                error: None,
            },
        );
        self.listings.insert(
            lib.path.clone(),
            DirListing {
                entries: vec![entry("src/lib/posts.ts", false, Some(GitBadge::Modified))],
                total_entries: 1,
                error: None,
            },
        );
        self.listings.insert(
            ui.path.clone(),
            DirListing {
                entries: vec![
                    entry("src/ui/Pager.tsx", false, Some(GitBadge::Added)),
                    entry("src/ui/Header.tsx", false, None),
                ],
                total_entries: 2,
                error: None,
            },
        );
        for dir in [src.path, app.path, blog.path, lib.path, ui.path] {
            self.expanded.insert(dir);
        }
        let page = root.join("src/app/blog/page.tsx");
        self.selected = Some(page);
        self.badges
            .insert("src/app/blog/page.tsx".into(), GitBadge::Modified);
        self.badges
            .insert("src/lib/posts.ts".into(), GitBadge::Modified);
        self.badges
            .insert("src/ui/Pager.tsx".into(), GitBadge::Added);
    }

    /// Replace git badges from the daemon repo status. The Explorer still owns directory
    /// polling; repository state has one owner in the source-control port path.
    pub fn set_git_badges(&mut self, badges: BTreeMap<String, GitBadge>) {
        if self.badges == badges {
            return;
        }
        self.badges = badges;
        let root = self.root.clone();
        let all_badges = self.badges.clone();
        if let Some(root) = root {
            for listing in self.listings.values_mut() {
                for entry in &mut listing.entries {
                    entry.badge = relative_key(&root, &entry.path)
                        .and_then(|key| all_badges.get(&key).copied());
                }
            }
        }
    }

    pub fn selected_file(&self) -> Option<&Path> {
        self.selected.as_deref()
    }

    fn drain_updates(&mut self) {
        let Some(rx) = &self.updates else {
            return;
        };
        let mut updates = Vec::new();
        while let Ok(update) = rx.try_recv() {
            updates.push(update);
        }
        for update in updates {
            match update {
                ExplorerUpdate::Dir {
                    dir, mut listing, ..
                } => {
                    self.loading.remove(&dir);
                    self.apply_badges(&mut listing);
                    self.listings.insert(dir, listing);
                }
                ExplorerUpdate::GitStatus { badges } => {
                    self.badges = badges;
                    let root = self.root.clone();
                    let all_badges = self.badges.clone();
                    if let Some(root) = root {
                        for listing in self.listings.values_mut() {
                            for entry in &mut listing.entries {
                                entry.badge = relative_key(&root, &entry.path)
                                    .and_then(|key| all_badges.get(&key).copied());
                            }
                        }
                    }
                }
            }
        }
    }

    fn apply_badges(&self, listing: &mut DirListing) {
        let Some(root) = &self.root else {
            return;
        };
        for entry in &mut listing.entries {
            entry.badge =
                relative_key(root, &entry.path).and_then(|key| self.badges.get(&key).copied());
        }
    }

    fn request_scan(&mut self, dir: &Path) {
        let cap = if self.show_more.contains(dir) {
            usize::MAX
        } else {
            DEFAULT_DIR_CAP
        };
        if self.loading.insert(dir.to_path_buf())
            && let Some(worker) = &self.worker
        {
            worker.send(ExplorerCommand::Scan {
                dir: dir.to_path_buf(),
                cap,
            });
        }
    }

    fn send_watch_list(&mut self) {
        let mut watched = BTreeSet::new();
        if let Some(root) = &self.root {
            watched.insert(root.clone());
        }
        watched.extend(self.expanded.iter().cloned());
        if watched != self.watched_sent {
            self.watched_sent = watched.clone();
            if let Some(worker) = &self.worker {
                worker.send(ExplorerCommand::Watch(watched));
            }
        }
    }

    fn visible_rows(&self) -> Vec<VisibleRow> {
        let mut out = Vec::new();
        let Some(root) = &self.root else {
            return out;
        };
        self.append_rows(root, 0, &mut out);
        out
    }

    fn append_rows(&self, dir: &Path, depth: usize, out: &mut Vec<VisibleRow>) {
        let Some(listing) = self.listings.get(dir) else {
            return;
        };
        for entry in &listing.entries {
            out.push(VisibleRow {
                kind: RowKind::Entry(entry.clone()),
                depth,
            });
            if entry.is_dir && self.expanded.contains(&entry.path) {
                self.append_rows(&entry.path, depth + 1, out);
            }
        }
        let hidden = listing.total_entries.saturating_sub(listing.entries.len());
        if hidden > 0 {
            out.push(VisibleRow {
                kind: RowKind::ShowMore {
                    dir: dir.to_path_buf(),
                    hidden,
                },
                depth,
            });
        }
    }

    fn rollup_badge(&self, entry: &ExplorerEntry) -> Option<GitBadge> {
        if let Some(badge) = entry.badge {
            return Some(badge);
        }
        if !entry.is_dir {
            return None;
        }
        let root = self.root.as_ref()?;
        let prefix = relative_key(root, &entry.path)?;
        let prefix = format!("{prefix}/");
        self.badges
            .iter()
            .find_map(|(path, badge)| path.starts_with(&prefix).then_some(*badge))
    }

    /// Draw the Explorer and return at most one user action for this frame.
    pub fn show(&mut self, ui: &mut Ui, theme: &Theme) -> Option<ExplorerAction> {
        self.drain_updates();
        self.send_watch_list();
        self.row_rects.clear();
        let c = theme.colors;
        ui.add_space(theme.space.s8);
        ui.horizontal(|ui| {
            ui.add_space(theme.space.s8);
            ui.label(
                RichText::new("Explorer")
                    .font(font_medium(theme.text.dense))
                    .color(c.text),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(theme.space.s8);
                let (refresh_rect, _) = ui.allocate_exact_size(
                    vec2(theme.sizes.icon_small, theme.sizes.icon_small),
                    Sense::hover(),
                );
                paint::circular_arrow(ui, refresh_rect, c.text_muted, true);
                ui.add_space(theme.space.s4);
                ui.label(
                    RichText::new("+")
                        .font(font_regular(theme.text.small))
                        .color(c.text_muted),
                );
            });
        });
        ui.add_space(theme.space.s4);

        let Some(root) = self.root.clone() else {
            return self.empty_no_project(ui, theme);
        };
        if self.loading.contains(&root) && !self.listings.contains_key(&root) {
            ui.add_space(theme.space.s16);
            ui.label(
                RichText::new("Loading…")
                    .font(font_regular(theme.text.small))
                    .color(c.text_muted),
            );
            return None;
        }
        if let Some(listing) = self.listings.get(&root)
            && let Some(error) = &listing.error
        {
            ui.add_space(theme.space.s16);
            ui.label(
                RichText::new("Cannot read this folder")
                    .font(font_regular(theme.text.small))
                    .color(c.error),
            );
            ui.label(
                RichText::new(error)
                    .font(font_regular(theme.text.micro))
                    .color(c.text_muted),
            );
            return None;
        }
        if self.listings.get(&root).is_some_and(DirListing::is_empty) {
            ui.add_space(theme.space.s16);
            ui.label(
                RichText::new("Empty")
                    .font(font_regular(theme.text.small))
                    .color(c.text_muted),
            );
            return None;
        }

        let rows = self.visible_rows();
        let row_height = (theme.text.small * theme.text.line + theme.space.s6).round();
        let mut action = None;
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for row in rows {
                    if let Some(found) = self.row(ui, theme, row, row_height) {
                        action = Some(found);
                    }
                }
            });
        action
    }

    fn empty_no_project(&mut self, ui: &mut Ui, theme: &Theme) -> Option<ExplorerAction> {
        let c = theme.colors;
        ui.add_space(ui.available_height() / 3.0);
        let mut action = None;
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("Open a folder")
                    .font(font_medium(theme.text.dense))
                    .color(c.text_muted),
            );
            ui.add_space(theme.space.s6);
            let button = egui::Button::new(
                RichText::new("Open folder…")
                    .font(font_regular(theme.text.small))
                    .color(c.text),
            )
            .fill(c.surface_2)
            .stroke(Stroke::new(1.0, c.border_strong))
            .corner_radius(CornerRadius::same(theme.radii.r8));
            let response = ui.add(button);
            AgentControl::button("explorer.open_folder", "Open folder…").attach(ui, &response);
            if response.clicked() {
                action = Some(ExplorerAction::OpenFolder);
            }
        });
        action
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        theme: &Theme,
        row: VisibleRow,
        row_height: f32,
    ) -> Option<ExplorerAction> {
        let c = theme.colors;
        let width = ui.available_width().max(1.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, row_height), Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, c.hover);
        }
        match row.kind {
            RowKind::ShowMore { dir, hidden } => {
                AgentControl::row(
                    format!("explorer.more:{}", path_hex(&dir, self.root.as_deref())),
                    format!("Show more ({hidden} hidden)"),
                )
                .attach(ui, &response);
                let x = rect.left() + theme.space.s8 + row.depth as f32 * theme.space.s14;
                ui.painter().text(
                    Pos2::new(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("Show more ({hidden} hidden)"),
                    font_regular(theme.text.small),
                    c.text_muted,
                );
                if response.clicked() {
                    self.show_more.insert(dir.clone());
                    self.loading.remove(&dir);
                    self.request_scan(&dir);
                }
                None
            }
            RowKind::Entry(entry) => {
                let selected = self.selected.as_ref() == Some(&entry.path);
                let hex = path_hex(&entry.path, self.root.as_deref());
                let shown =
                    relative_key(self.root.as_deref().unwrap_or(Path::new("")), &entry.path)
                        .unwrap_or_else(|| entry.name.clone());
                let control = if entry.is_dir {
                    AgentControl::row(format!("explorer.toggle:{hex}"), shown)
                } else {
                    AgentControl::row(format!("explorer.row:{hex}"), shown)
                };
                control.selected(selected).attach(ui, &response);
                if selected {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::ZERO, c.selected);
                }
                let indent = theme.space.s8 + row.depth as f32 * theme.space.s14;
                let label_x = if entry.is_dir {
                    let expanded = self.expanded.contains(&entry.path);
                    paint::expansion_triangle(
                        ui,
                        Pos2::new(
                            rect.left() + indent + theme.sizes.tree_expander / 2.0,
                            rect.center().y,
                        ),
                        expanded,
                        theme.sizes.tree_expander,
                        c.text_muted,
                    );
                    rect.left() + indent + theme.space.s10
                } else {
                    rect.left() + indent
                };
                let color = if entry.ignored {
                    c.text_disabled
                } else if selected {
                    c.text_strong
                } else {
                    c.text_2
                };
                ui.painter().text(
                    Pos2::new(label_x, rect.center().y),
                    Align2::LEFT_CENTER,
                    &entry.name,
                    font_regular(theme.text.small),
                    color,
                );
                if let Some(badge) = self.rollup_badge(&entry) {
                    let badge_color = match badge {
                        GitBadge::Modified => c.warn,
                        GitBadge::Added => c.ok,
                        GitBadge::Deleted => c.error,
                        GitBadge::Unmerged => c.review,
                        GitBadge::Untracked | GitBadge::Renamed | GitBadge::Copied => c.text_muted,
                    };
                    if entry.is_dir {
                        ui.painter().circle_filled(
                            Pos2::new(rect.right() - theme.space.s12, rect.center().y),
                            theme.sizes.chip_dot_small / 2.0,
                            badge_color,
                        );
                    } else {
                        ui.painter().text(
                            Pos2::new(rect.right() - theme.space.s8, rect.center().y),
                            Align2::RIGHT_CENTER,
                            badge.label(),
                            font_regular(theme.text.chip_small),
                            badge_color,
                        );
                    }
                }
                self.row_rects
                    .push((entry.path.clone(), rect, entry.is_dir));
                if response.clicked() {
                    if entry.is_dir {
                        if !self.expanded.insert(entry.path.clone()) {
                            self.expanded.remove(&entry.path);
                        } else if !self.listings.contains_key(&entry.path) {
                            self.request_scan(&entry.path);
                        }
                        self.send_watch_list();
                    } else {
                        self.selected = Some(entry.path.clone());
                        return Some(ExplorerAction::OpenFile(entry.path));
                    }
                }
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Instant;

    use egui::{Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};

    use super::*;

    fn fixture_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "forge-explorer-watch-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("fixture root");
        root
    }

    #[test]
    fn explorer_poll_detects_new_file() {
        let root = fixture_root("poll");
        fs::write(root.join("first.txt"), "one").expect("first");
        let mut explorer = Explorer::default().with_poll_interval(Duration::from_millis(25));
        explorer.set_root(&root, None);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !explorer.listings.contains_key(&root) && Instant::now() < deadline {
            explorer.drain_updates();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(
            explorer.listings.contains_key(&root),
            "initial scan did not arrive"
        );
        fs::write(root.join("agent-created.txt"), "new").expect("new file");
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut found = false;
        while Instant::now() < deadline {
            explorer.drain_updates();
            if explorer
                .listings
                .get(&root)
                .is_some_and(|l| l.entries.iter().any(|e| e.name == "agent-created.txt"))
            {
                found = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(found, "poll did not detect the new file");
        let _ = fs::remove_dir_all(root);
    }

    fn frame(ctx: &Context, explorer: &mut Explorer, theme: &Theme, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0))),
            events,
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            let _ = explorer.show(ui, theme);
        });
        full.textures_delta.clear();
    }

    #[test]
    fn clicking_file_emits_open_file() {
        let ctx = Context::default();
        Theme::install_fonts(&ctx);
        let theme = Theme::forge_dark();
        let root = PathBuf::from("click-project");
        let file = root.join("main.rs");
        let mut explorer = Explorer {
            root: Some(root.clone()),
            ..Explorer::default()
        };
        explorer.listings.insert(
            root,
            DirListing {
                entries: vec![ExplorerEntry {
                    path: file.clone(),
                    name: "main.rs".to_owned(),
                    is_dir: false,
                    ignored: false,
                    badge: None,
                }],
                total_entries: 1,
                error: None,
            },
        );
        frame(&ctx, &mut explorer, &theme, vec![]);
        let (_, rect, _) = explorer.row_rects.first().cloned().expect("file row rect");
        let pos = rect.center();
        frame(&ctx, &mut explorer, &theme, vec![Event::PointerMoved(pos)]);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &mut explorer, &theme, vec![button(true)]);
        let mut emitted = None;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0))),
            events: vec![button(false)],
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            emitted = explorer.show(ui, &theme);
        });
        full.textures_delta.clear();
        assert_eq!(emitted, Some(ExplorerAction::OpenFile(file)));
    }
}
