//! Classification of engine tool names into the transcript's user-facing groups.

/// The user-facing kind of one tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ToolKind {
    /// A query against a project index.
    IndexQuery,
    /// Reading one or more files.
    FileRead,
    /// Searching files or symbols without an index query.
    Search,
    /// Editing files.
    Edit,
    /// Running a shell command or process.
    Command,
    /// Anything else.
    Other,
}

impl ToolKind {
    /// Classify an engine-reported tool name. Engines use different casing and
    /// sometimes nest the effective name (`mcp__server__tool`), so matching is
    /// deliberately case-insensitive and suffix-aware.
    pub fn from_tool_name(name: &str) -> Self {
        let lowered = name.to_ascii_lowercase();
        let short = lowered
            .rsplit("__")
            .next()
            .unwrap_or(lowered.as_str())
            .trim_end_matches("tool_call")
            .trim_end_matches("toolcall");
        if short.contains("codegraph") || short.contains("index") {
            ToolKind::IndexQuery
        } else if matches!(
            short,
            "read" | "read_file" | "readfile" | "view" | "cat" | "open" | "file_read"
        ) || short.starts_with("read_")
        {
            ToolKind::FileRead
        } else if short.contains("search")
            || short.contains("grep")
            || short.contains("glob")
            || short.contains("find")
            || short == "ls"
            || short == "list"
            || short.starts_with("list_")
        {
            ToolKind::Search
        } else if short.contains("edit")
            || short.contains("write")
            || short.contains("patch")
            || short.contains("replace")
            || short.contains("apply_diff")
            || short.contains("delete")
            || short.contains("create")
        {
            ToolKind::Edit
        } else if short.contains("bash")
            || short.contains("shell")
            || short.contains("command")
            || short.contains("terminal")
            || short.contains("process")
            || short == "run"
            || short.starts_with("run_")
        {
            ToolKind::Command
        } else {
            ToolKind::Other
        }
    }

    /// Whether this kind is part of code exploration.
    pub fn is_exploration(self) -> bool {
        matches!(
            self,
            ToolKind::IndexQuery | ToolKind::FileRead | ToolKind::Search
        )
    }

    /// Singular noun used in a grouped summary.
    pub fn noun(self) -> &'static str {
        match self {
            ToolKind::IndexQuery => "index query",
            ToolKind::FileRead => "file read",
            ToolKind::Search => "search",
            ToolKind::Edit => "file edit",
            ToolKind::Command => "command",
            ToolKind::Other => "tool call",
        }
    }
}

/// Ordered count of one kind inside a group.
pub fn ordered_kinds() -> [ToolKind; 6] {
    [
        ToolKind::IndexQuery,
        ToolKind::FileRead,
        ToolKind::Search,
        ToolKind::Edit,
        ToolKind::Command,
        ToolKind::Other,
    ]
}
