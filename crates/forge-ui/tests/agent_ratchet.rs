#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

use egui::accesskit::Role;
use egui::{Context, Pos2, RawInput, Rect, vec2};
use forge_ui::Shell;
use forge_ui::drive::mark::VIEW_ONLY_CLASS;
use forge_ui::drive::{DriveContext, Refs, SnapshotArgs, Tree, snapshot};
use forge_ui::ide::LayoutMode;

struct Screen {
    ctx: Context,
    shell: Shell,
    time: f64,
}

impl Screen {
    fn new(make: fn(&Context) -> Shell) -> Self {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let shell = make(&ctx);
        Screen {
            ctx,
            shell,
            time: 0.0,
        }
    }

    fn tree(&mut self) -> Tree {
        let mut tree = None;
        for _ in 0..4 {
            self.time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                time: Some(self.time),
                ..Default::default()
            };
            let Screen { ctx, shell, .. } = self;
            let mut out = ctx.run_ui(input, |ui| {
                shell.show(ui);
            });
            out.textures_delta.clear();
            tree = Tree::capture(ctx, &out);
        }
        tree.expect("accesskit tree")
    }

    fn unnamed_interactive(&self, tree: &Tree) -> Vec<String> {
        let mut unnamed = Vec::new();
        self.ctx.viewport(|viewport| {
            for (_, widgets) in viewport.prev_pass.widgets.layers() {
                for widget in widgets {
                    if !widget.sense.interactive() || !widget.visible {
                        continue;
                    }
                    let node = tree.node(widget.id.value());
                    if node.is_some_and(|node| matches!(node.role(), Role::Label | Role::TextRun)) {
                        continue;
                    }
                    let named = node.is_some_and(|node| {
                        node.author_id().is_some() || node.class_name() == Some(VIEW_ONLY_CLASS)
                    });
                    if !named {
                        let label = node.map(|_| tree.label(widget.id.value()));
                        unnamed.push(format!(
                            "{:?} {:?} at {:?}",
                            widget.id,
                            label.unwrap_or_default(),
                            widget.rect
                        ));
                    }
                }
            }
        });
        unnamed
    }
}

fn sample() -> Screen {
    Screen::new(Shell::new_sample)
}

fn text_of(tree: &Tree, root: Option<&str>) -> String {
    let dctx = DriveContext::default();
    let args = SnapshotArgs {
        root: root.map(|r| r.parse().expect("target")),
        ..Default::default()
    };
    snapshot(tree, &dctx, &mut Refs::new(), &args)
        .expect("snapshot")
        .0
}

#[test]
fn title_bar_controls_have_agent_ids() {
    let mut browser = sample();
    browser.shell.open_sample_browser();
    let tree = browser.tree();
    for id in ["title.browser", "title.browser.agent", "title.browser.mine"] {
        assert!(tree.find_author(id).is_some(), "missing {id}");
    }
    let mut screen = sample();
    let tree = screen.tree();
    for id in [
        "title_bar",
        "title.app.code",
        "title.app.seo",
        "title.app.automations",
        "title.project",
        "title.branch",
        "title.mode.agentic",
        "title.mode.ide",
        "title.search",
        "title.agents",
        "title.browser",
        "title.layout.left",
        "title.layout.bottom",
        "title.layout.right",
        "title.settings",
        "title.window.min",
        "title.window.max",
        "title.window.close",
    ] {
        assert!(tree.find_author(id).is_some(), "missing {id}");
    }
    for id in ["title.window.min", "title.window.max", "title.window.close"] {
        assert!(tree.mark(tree.find_author(id).unwrap()).protected, "{id}");
    }
    let code = tree.find_author("title.app.code").unwrap();
    assert_eq!(tree.node(code).unwrap().is_selected(), Some(true));
    let agentic = tree.find_author("title.mode.agentic").unwrap();
    assert_eq!(tree.node(agentic).unwrap().is_selected(), Some(true));

    let mut ide = sample();
    ide.shell.set_layout_mode(LayoutMode::Ide);
    let tree = ide.tree();
    assert!(tree.find_author("title.dev").is_some(), "missing title.dev");
}

#[test]
fn tab_strip_controls_are_named_and_close_is_protected() {
    let mut screen = sample();
    screen.shell.open_sample_browser();
    let ids: Vec<u64> = screen
        .shell
        .browser_pane()
        .expect("sample browser")
        .segment_tabs()
        .iter()
        .map(|tab| tab.id.0)
        .collect();
    assert!(!ids.is_empty());
    let tree = screen.tree();
    for id in ids {
        let tab = tree
            .find_author(&format!("browser.tab:{id}"))
            .unwrap_or_else(|| panic!("missing browser.tab:{id}"));
        assert!(!tree.mark(tab).protected, "browser.tab:{id}");
        let close = tree
            .find_author(&format!("browser.tab.close:{id}"))
            .unwrap_or_else(|| panic!("missing browser.tab.close:{id}"));
        assert!(
            tree.mark(close).protected,
            "browser.tab.close:{id} must be a person's control"
        );
    }
    let new = tree
        .find_author("browser.tab.new")
        .expect("browser.tab.new");
    assert!(!tree.mark(new).protected);
}

#[test]
fn disabled_controls_say_why() {
    let mut screen = sample();
    let tree = screen.tree();
    for (id, reason) in [
        ("title.app.seo", "arrives in M11"),
        ("title.app.automations", "arrives in M12"),
        ("title.search", "arrives in S5"),
        ("title.settings", "arrives in M8"),
    ] {
        let node = tree.node(tree.find_author(id).unwrap()).unwrap();
        assert!(node.is_disabled(), "{id}");
        assert_eq!(node.description(), Some(reason), "{id}");
    }
    let enabled = tree
        .node(tree.find_author("title.app.code").unwrap())
        .unwrap();
    assert!(!enabled.is_disabled());

    for id in tree.author_ids() {
        let node = tree.node(tree.find_author(id).unwrap()).unwrap();
        if node.is_disabled() {
            assert!(
                node.description().is_some_and(|reason| !reason.is_empty()),
                "{id} is disabled without a reason"
            );
        }
    }
}

#[test]
fn sessions_rows_and_counts_are_named() {
    let mut screen = sample();
    let tree = screen.tree();
    let rows: Vec<(i64, String)> = screen
        .shell
        .agent_state()
        .sessions
        .iter()
        .map(|row| (row.session.id.0, row.session.title.clone()))
        .collect();
    assert!(!rows.is_empty());
    for (id, _) in &rows {
        assert!(
            tree.find_author(&format!("session.row:{id}")).is_some(),
            "row {id}"
        );
        assert!(
            tree.find_author(&format!("session.menu:{id}")).is_some(),
            "menu {id}"
        );
    }
    let selected = screen.shell.agent_state().selected.unwrap();
    let node = tree
        .find_author(&format!("session.row:{}", selected.0))
        .unwrap();
    assert_eq!(tree.node(node).unwrap().is_selected(), Some(true));
    assert_eq!(
        tree.label(node),
        rows.iter().find(|(id, _)| *id == selected.0).unwrap().1
    );

    let new = tree.find_author("sessions.new").unwrap();
    assert_eq!(tree.mark(new).action, Some("session.create"));
    assert!(tree.find_author("sessions.filter").is_some());

    let text = text_of(&tree, Some("sessions"));
    assert!(
        text.contains(&format!("sessions ({} rows)", rows.len())),
        "{text}"
    );

    let empty = Screen::new(Shell::new).tree();
    assert!(empty.find_author("sessions.open_folder").is_some());
    assert!(empty.find_author("empty.action").is_some());
    assert!(empty.find_author("sessions.filter").is_some());
}

#[test]
fn composer_controls_are_named() {
    let mut screen = sample();
    let tree = screen.tree();
    for id in [
        "composer",
        "composer.input",
        "composer.plus",
        "composer.agent",
        "composer.menu",
        "composer.mode.build",
        "composer.mode.plan",
        "composer.mode.ask",
    ] {
        assert!(tree.find_author(id).is_some(), "missing {id}");
    }
    let build = tree.find_author("composer.mode.build").unwrap();
    assert_eq!(tree.node(build).unwrap().is_selected(), Some(true));

    let send = tree.find_author("composer.send").unwrap();
    let node = tree.node(send).unwrap();
    assert!(node.is_disabled());
    assert_eq!(node.description(), Some("type a message first"));
    assert_eq!(tree.mark(send).action, Some("session.send"));

    let preset = tree.find_author("composer.agent.default").unwrap();
    assert!(tree.node(preset).unwrap().is_disabled());

    screen.shell.agent_state_mut().selected_ui().unwrap().draft = "Add a footer".to_owned();
    let tree = screen.tree();
    let send = tree.find_author("composer.send").unwrap();
    assert!(!tree.node(send).unwrap().is_disabled());
    assert_eq!(tree.mark(send).action, Some("session.send"));
}

fn baseline_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/agent_ratchet.json")
}

#[test]
fn interactive_controls_without_agent_id_never_grow_per_screen() {
    let screens: Vec<(&str, Screen)> = vec![
        ("no_project", Screen::new(Shell::new)),
        ("agentic_sample", sample()),
        ("agentic_sample_browser", {
            let mut screen = sample();
            screen.shell.open_sample_browser();
            screen
        }),
        ("ide_sample", {
            let mut screen = sample();
            screen.shell.set_layout_mode(LayoutMode::Ide);
            screen
        }),
    ];
    let mut current = BTreeMap::new();
    let mut details = BTreeMap::new();
    for (name, mut screen) in screens {
        let tree = screen.tree();
        let unnamed = screen.unnamed_interactive(&tree);
        current.insert(name.to_owned(), unnamed.len());
        details.insert(name, unnamed);
    }

    let path = baseline_path();
    let baseline: BTreeMap<String, usize> =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read agent_ratchet.json"))
            .expect("parse agent_ratchet.json");
    let grown: Vec<String> = current
        .iter()
        .filter_map(|(name, &now)| match baseline.get(name) {
            Some(&was) if now <= was => None,
            Some(&was) => Some(format!("{name}: {was} -> {now}")),
            None => Some(format!("{name}: not in the baseline, has {now}")),
        })
        .collect();
    assert!(
        grown.is_empty(),
        "interactive controls without an agent id grew (name them with AgentControl): {grown:?}\n{details:#?}"
    );
    if current != baseline {
        let text = serde_json::to_string_pretty(&current).expect("serialize baseline");
        std::fs::write(&path, text + "\n").expect("write agent_ratchet.json");
    }
}
