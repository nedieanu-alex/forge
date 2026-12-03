//! A scripted fake `codegraph` binary for the M6 acceptance test. It implements the
//! allow-listed CLI surface (`--version`, `init`/`index`, `sync`, `status --json --strict`,
//! `explore <query> --json`) over a naive symbol scan of the working directory, records every
//! invocation in `.codegraph/invocations.log`, and never touches the network or telemetry.
//! Test-only: it ships no production behaviour and is never installed for users.

use std::path::{Path, PathBuf};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    record_invocation(&cwd, &args);
    let code = match args.first().map(String::as_str) {
        Some("--version") => {
            println!("codegraph 1.6.7");
            0
        }
        Some("init") | Some("index") | Some("sync") => {
            let index = scan(&cwd);
            write_index(&cwd, &index);
            println!("100%");
            0
        }
        Some("status") => {
            let index = read_index(&cwd);
            match index {
                Some((files, symbols)) => {
                    println!("{{\"files\":{files},\"symbols\":{symbols}}}");
                }
                None => println!("{{\"present\":false}}"),
            }
            0
        }
        Some("explore") => {
            let query = args.get(1).cloned().unwrap_or_default().to_lowercase();
            let matches = read_symbols(&cwd)
                .into_iter()
                .filter(|line| line.to_lowercase().contains(&query))
                .collect::<Vec<_>>();
            let text = if matches.is_empty() {
                "no matching symbols".to_owned()
            } else {
                matches.join("\n")
            };
            let json = serde_json_escape(&text);
            println!("{{\"text\":\"{json}\"}}");
            0
        }
        _ => {
            eprintln!("fake codegraph: unsupported argv");
            2
        }
    };
    std::process::exit(code);
}

fn serde_json_escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn record_invocation(cwd: &Path, args: &[String]) {
    let dir = cwd.join(".codegraph");
    if std::fs::create_dir_all(&dir).is_ok() {
        let line = format!(
            "{} | telemetry={:?}\n",
            args.join(" "),
            std::env::var("CODEGRAPH_TELEMETRY").unwrap_or_default()
        );
        let _ = append_file(&dir.join("invocations.log"), &line);
    }
}

fn append_file(path: &Path, line: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    file.write_all(line.as_bytes())
}

fn index_path(cwd: &Path) -> PathBuf {
    cwd.join(".codegraph").join("fake-index.json")
}

fn write_index(cwd: &Path, symbols: &[String]) {
    let dir = cwd.join(".codegraph");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let body = symbols.join("\n");
    let _ = std::fs::write(index_path(cwd), body);
}

fn read_symbols(cwd: &Path) -> Vec<String> {
    std::fs::read_to_string(index_path(cwd))
        .map(|body| body.lines().map(str::to_owned).collect())
        .unwrap_or_default()
}

fn read_index(cwd: &Path) -> Option<(u32, u32)> {
    if !cwd.join(".codegraph").is_dir() {
        return None;
    }
    let symbols = read_symbols(cwd);
    let files = symbols
        .iter()
        .filter_map(|line| line.split(" :: ").next())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    Some((files as u32, symbols.len() as u32))
}

/// Naive symbol scan: lines that look like function or type definitions in text files,
/// recorded as `path :: line`. Good enough for the scripted acceptance chain.
fn scan(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules") {
            continue;
        }
        if path.is_dir() {
            walk(root, &path, out);
        } else if let Ok(body) = std::fs::read_to_string(&path) {
            let relative = path
                .strip_prefix(root)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or_else(|_| name.clone());
            for line in body.lines() {
                let trimmed = line.trim();
                if looks_like_symbol(trimmed) {
                    out.push(format!("{relative} :: {trimmed}"));
                }
            }
        }
    }
}

fn looks_like_symbol(line: &str) -> bool {
    line.starts_with("fn ")
        || line.starts_with("pub fn ")
        || line.starts_with("function ")
        || line.starts_with("export function ")
        || line.starts_with("def ")
        || line.starts_with("class ")
        || line.starts_with("struct ")
        || line.starts_with("impl ")
}
