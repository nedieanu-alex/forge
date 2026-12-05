#![allow(clippy::expect_used, clippy::unwrap_used)]

use egui::{Context, Pos2, RawInput, Rect, Ui, vec2};
use forge_core::surface::{Class, catalogue, later_ids};
use forge_core::ui_drive::{UiCall, UiError, UiRequest};
use forge_ui::Shell;
use forge_ui::drive::{FnUi, HeadlessWindow, Tree};
use forge_ui::ide::LayoutMode;
use forge_ui::ide::scm::ScmPanel;
use forge_ui::theme::Theme;

const DESTRUCTIVE: [&str; 3] = ["repo.discard", "session.delete", "session.rewind"];

fn capture(ctx: &Context, mut frame: impl FnMut(&mut Ui)) -> Tree {
    ctx.enable_accesskit();
    let mut time = 0.0;
    let mut tree = None;
    for _ in 0..4 {
        time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(time),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, &mut frame);
        out.textures_delta.clear();
        tree = Tree::capture(ctx, &out);
    }
    tree.expect("accesskit tree")
}

fn shell_tree(make: impl FnOnce(&mut Shell)) -> Tree {
    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    make(&mut shell);
    capture(&ctx, |ui| {
        shell.show(ui);
    })
}

fn scm_tree(prepare: impl FnOnce(&mut ScmPanel)) -> Tree {
    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut panel = ScmPanel::default();
    panel.load_sample();
    prepare(&mut panel);
    capture(&ctx, |ui| panel.show(ui, &theme, None))
}

fn marked(tree: &Tree) -> Vec<(String, forge_ui::drive::Mark)> {
    tree.author_ids()
        .into_iter()
        .filter_map(|id| {
            let node = tree.find_author(id)?;
            Some((id.to_owned(), tree.mark(node)))
        })
        .collect()
}

fn assert_actions_are_protected(screen: &str, tree: &Tree) {
    let later = later_ids();
    for (id, mark) in marked(tree) {
        let Some(action) = mark.action else {
            continue;
        };
        let must_protect = match catalogue().action(action) {
            Ok(spec) => !matches!(spec.class, Class::Read | Class::Write),
            Err(_) => {
                assert!(
                    later.contains(&action),
                    "{screen}: {id} names action {action}, which is neither in the catalogue nor in later_ids()"
                );
                false
            }
        };
        if must_protect || DESTRUCTIVE.contains(&action) {
            assert!(
                mark.protected,
                "{screen}: {id} runs {action} and must be protected"
            );
        }
    }
}

#[test]
fn controls_running_destructive_external_or_admin_actions_are_protected() {
    let screens: Vec<(&str, Tree)> = vec![
        ("no_project", {
            let ctx = Context::default();
            let mut shell = Shell::new(&ctx);
            capture(&ctx, |ui| {
                shell.show(ui);
            })
        }),
        ("agentic_sample", shell_tree(|_| {})),
        (
            "agentic_sample_browser",
            shell_tree(Shell::open_sample_browser),
        ),
        (
            "ide_sample",
            shell_tree(|shell| shell.set_layout_mode(LayoutMode::Ide)),
        ),
        (
            "ide_source_control",
            shell_tree(|shell| {
                shell.set_layout_mode(LayoutMode::Ide);
                shell.show_source_control();
            }),
        ),
        (
            "scm_discard_confirm",
            scm_tree(|panel| panel.begin_discard_file("src/lib/posts.ts")),
        ),
        ("scm_sample", scm_tree(|_| {})),
    ];
    let mut seen_protected_action = 0;
    for (name, tree) in &screens {
        assert_actions_are_protected(name, tree);
        seen_protected_action += marked(tree)
            .iter()
            .filter(|(_, mark)| mark.protected && mark.action.is_some())
            .count();
    }
    assert!(
        seen_protected_action >= 3,
        "the walk must reach protected destructive controls, saw {seen_protected_action}"
    );
}

#[test]
fn scm_controls_name_their_actions() {
    let tree = scm_tree(|_| {});
    let hex = |path: &str| forge_ui::ide::agent_id::fnv_hex(path.as_bytes());
    let expect = |id: &str, action: Option<&str>, protected: bool| {
        let node = tree
            .find_author(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        let mark = tree.mark(node);
        assert_eq!(mark.action, action, "{id}");
        assert_eq!(mark.protected, protected, "{id}");
    };
    expect("scm.message", None, false);
    expect("scm.commit", Some("repo.commit"), false);
    expect("scm.branch.menu", None, false);
    let page = "src/app/blog/page.tsx";
    expect(&format!("scm.file:{}", hex(page)), None, false);
    expect(
        &format!("scm.stage:{}", hex(page)),
        Some("repo.stage"),
        false,
    );
    expect(
        &format!("scm.discard:{}", hex(page)),
        Some("repo.discard"),
        true,
    );
    expect(
        &format!("scm.file.staged:{}", hex("src/ui/Pager.tsx")),
        None,
        false,
    );
    expect(
        &format!("scm.unstage:{}", hex("src/ui/Pager.tsx")),
        Some("repo.unstage"),
        false,
    );
    expect("scm.hunk.stage:sample-hunk", Some("repo.stage"), false);
    expect("scm.hunk.discard:sample-hunk", Some("repo.discard"), true);

    let commit = tree.node(tree.find_author("scm.commit").unwrap()).unwrap();
    assert!(commit.is_disabled());
    assert!(
        commit
            .description()
            .is_some_and(|reason| !reason.is_empty())
    );

    let confirm = scm_tree(|panel| panel.begin_discard_file(page));
    let node = confirm.find_author("scm.discard.confirm").unwrap();
    assert_eq!(confirm.mark(node).action, Some("repo.discard"));
    assert!(confirm.mark(node).protected);
    assert!(confirm.find_author("scm.discard.cancel").is_some());
}

#[test]
fn scm_branch_popup_names_branches_and_create() {
    let tree = scm_tree(ScmPanel::open_branch_popup_for_test);
    for id in [
        "scm.branch:0",
        "scm.branch:1",
        "scm.branch.new",
        "scm.branch.name",
    ] {
        assert!(tree.find_author(id).is_some(), "missing {id}");
    }
    let switch = tree.find_author("scm.branch:1").unwrap();
    assert_eq!(tree.mark(switch).action, Some("repo.branch.switch"));
    let create = tree
        .node(tree.find_author("scm.branch.new").unwrap())
        .unwrap();
    assert!(create.is_disabled());
}

#[test]
fn a_protected_scm_discard_refuses_an_agent_click() {
    let theme = Theme::forge_dark();
    let mut panel = ScmPanel::default();
    panel.load_sample();
    let mut window = HeadlessWindow::new(
        Context::default(),
        FnUi::new(move |ui: &mut Ui| panel.show(ui, &theme, None)),
        vec2(600.0, 900.0),
    );
    let hex = forge_ui::ide::agent_id::fnv_hex(b"src/app/blog/page.tsx");
    let result = window.call(UiCall {
        project: None,
        request: UiRequest::Click {
            target: format!("scm.discard:{hex}").parse().expect("target"),
            double: false,
            secondary: false,
        },
    });
    assert!(
        matches!(result, Err(UiError::Protected { .. })),
        "{result:?}"
    );
}

#[test]
fn ide_controls_use_the_planned_ids() {
    let tree = shell_tree(|shell| shell.set_layout_mode(LayoutMode::Ide));
    for id in [
        "ide.activity.explorer",
        "ide.activity.source_control",
        "ide.activity.search",
        "ide.activity.settings",
        "bottom.tab.terminal",
        "bottom.tab.problems",
        "bottom.tab.tests",
        "bottom.tab.output",
        "editor.text",
        "editor.crumb:0",
        "ide.right.agent",
        "ide.right.heads",
    ] {
        assert!(tree.find_author(id).is_some(), "missing {id}");
    }
    let hex = |path: &str| forge_ui::ide::agent_id::fnv_hex(path.as_bytes());
    let page = "src/app/blog/page.tsx";
    for id in [
        format!("explorer.row:{}", hex(page)),
        format!("explorer.toggle:{}", hex("src")),
        format!("editor.tab:{}", hex(page)),
        format!("editor.tab.close:{}", hex(page)),
    ] {
        assert!(tree.find_author(&id).is_some(), "missing {id}");
    }
    let search = tree
        .node(tree.find_author("ide.activity.search").unwrap())
        .unwrap();
    assert!(search.is_disabled());
    assert_eq!(search.description(), Some("not built yet"));
    let explorer = tree
        .node(tree.find_author("ide.activity.explorer").unwrap())
        .unwrap();
    assert_eq!(explorer.is_selected(), Some(true));
    let row = tree
        .node(
            tree.find_author(&format!("explorer.row:{}", hex(page)))
                .unwrap(),
        )
        .unwrap();
    assert_eq!(row.is_selected(), Some(true));
}

#[test]
fn browser_and_heads_controls_use_the_planned_ids() {
    let browser = shell_tree(Shell::open_sample_browser);
    for id in [
        "browser.back",
        "browser.forward",
        "browser.reload",
        "browser.address",
        "browser.device.desktop",
        "browser.device.laptop",
        "browser.device.tablet",
        "browser.device.phone",
        "browser.devtools.console",
        "browser.devtools.network",
        "browser.steer",
    ] {
        let node = browser
            .find_author(id)
            .unwrap_or_else(|| panic!("missing {id}"));
        let node = browser.node(node).unwrap();
        if node.is_disabled() {
            assert!(
                node.description().is_some_and(|reason| !reason.is_empty()),
                "{id} is disabled without a reason"
            );
        }
    }

    let agentic = shell_tree(|_| {});
    let head = agentic
        .author_ids()
        .into_iter()
        .find(|id| id.starts_with("head.row:"))
        .expect("a sample head row");
    let hid = head.trim_start_matches("head.row:");
    for prefix in ["head.stop", "head.message", "head.diff", "head.open"] {
        assert!(
            agentic.find_author(&format!("{prefix}:{hid}")).is_some(),
            "missing {prefix}:{hid}"
        );
    }
    let open = agentic.find_author(&format!("head.open:{hid}")).unwrap();
    assert!(
        agentic.mark(open).protected,
        "head.open opens the OS file manager"
    );
}
