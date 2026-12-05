#![allow(clippy::unwrap_used, clippy::expect_used)]

use forge_core::browser::{BrowserAccess, BrowserCall, BrowserError, BrowserReply};
use forge_core::hydra::{HeadCall, HeadReply, HeadsView, McpScope, UiAccess, builtin_recipes};
use forge_core::index::{IndexCall, IndexError, IndexReply};
use forge_mcp::{BoxFuture, ToolBackend, ToolError, tools_list};

const BUDGET_TOKENS: usize = 3000;

struct Scoped(McpScope);

impl ToolBackend for Scoped {
    fn scope(&self) -> McpScope {
        self.0
    }

    fn heads<'a>(&'a self, _call: HeadCall) -> BoxFuture<'a, Result<HeadReply, ToolError>> {
        Box::pin(async {
            Ok(HeadReply::Listed(HeadsView {
                pair: Some(builtin_recipes()[0].view()),
                heads: vec![],
            }))
        })
    }

    fn index<'a>(
        &'a self,
        _call: IndexCall,
    ) -> BoxFuture<'a, Result<Result<IndexReply, IndexError>, ToolError>> {
        Box::pin(async { Ok(Err(IndexError::NotInstalled)) })
    }

    fn browser<'a>(
        &'a self,
        _call: BrowserCall,
    ) -> BoxFuture<'a, Result<Result<BrowserReply, BrowserError>, ToolError>> {
        Box::pin(async { Ok(Err(BrowserError::NoWindow)) })
    }
}

fn turn_kinds() -> [(&'static str, McpScope); 6] {
    [
        (
            "ask/plan",
            McpScope::index_only().with_browser(BrowserAccess::ReadOnly),
        ),
        (
            "build",
            McpScope::index_only()
                .with_build(true)
                .with_browser(BrowserAccess::Full),
        ),
        (
            "pair-lead build",
            McpScope::heads_and_index()
                .with_build(true)
                .with_browser(BrowserAccess::Full),
        ),
        (
            "build + ui-read",
            McpScope::index_only()
                .with_build(true)
                .with_browser(BrowserAccess::Full)
                .with_ui(UiAccess::Read),
        ),
        (
            "build + ui-drive",
            McpScope::index_only()
                .with_build(true)
                .with_browser(BrowserAccess::Full)
                .with_ui(UiAccess::Drive),
        ),
        (
            "pair-lead build + ui-drive",
            McpScope::heads_and_index()
                .with_build(true)
                .with_browser(BrowserAccess::Full)
                .with_ui(UiAccess::Drive),
        ),
    ]
}

#[tokio::test]
async fn tools_list_names_do_not_grow_with_the_catalogue() {
    let mut text = String::new();
    for (kind, scope) in turn_kinds() {
        let list = tools_list(&Scoped(scope)).await.expect("tools/list");
        let names: Vec<&str> = list["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .filter_map(|tool| tool["name"].as_str())
            .collect();
        text.push_str(&format!("{kind}: {}\n", names.join(", ")));
    }
    insta::assert_snapshot!(text);
}

#[tokio::test]
async fn tools_list_fits_the_token_budget_for_every_turn_kind() {
    for (kind, scope) in turn_kinds() {
        let list = tools_list(&Scoped(scope)).await.expect("tools/list");
        let bytes = serde_json::to_string(&list).expect("encode").len();
        let tokens = bytes.div_ceil(4);
        let count = list["tools"].as_array().map_or(0, Vec::len);
        println!("tools/list {kind}: {count} tools, {bytes} bytes, ~{tokens} tokens");
        assert!(
            tokens <= BUDGET_TOKENS,
            "{kind}: ~{tokens} tokens over the {BUDGET_TOKENS} budget"
        );
    }
}
