//! Hyprland configuration discovery, including included files.
//!
//! Two config formats exist in the wild and both are handled here:
//!
//! - **Classic (`hyprland.conf`)** — hyprlang text, where `source = path` pulls
//!   in another file.
//! - **Lua (`hyprland.lua`)** — Hyprland's Lua configuration API, where
//!   `require("name")` and `dofile("path")` load other files.
//!
//! Discovery only reads: it never writes, reloads, or applies anything. Every
//! file is reported with the directive and line that included it, unresolved
//! includes are listed instead of silently dropped, and cycles are detected.

use std::path::{Path, PathBuf};

use app_core::ConfigRoot;
use serde::Serialize;

use crate::host::HyprlandHost;

/// Main classic hyprlang config file name.
pub const CLASSIC_MAIN: &str = "hyprland.conf";
/// Main Lua config file name (Hyprland 0.57+).
pub const LUA_MAIN: &str = "hyprland.lua";
/// How deep `source`/`require` chains are followed before reporting a warning.
pub const MAX_SOURCE_DEPTH: usize = 16;

/// Syntax family of a Hyprland config file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HyprlandConfigFormat {
    Classic,
    Lua,
}

impl HyprlandConfigFormat {
    /// Classifies a path by extension; unknown extensions are treated as classic.
    pub fn from_path(path: &Path) -> Self {
        if path.extension().and_then(|ext| ext.to_str()) == Some("lua") {
            Self::Lua
        } else {
            Self::Classic
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Classic => "hyprlang (.conf)",
            Self::Lua => "Lua (.lua)",
        }
    }
}

/// One config file that was read, with its place in the include chain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandConfigFile {
    pub path: PathBuf,
    pub format: HyprlandConfigFormat,
    /// The file whose directive included this one; `None` for the main config.
    pub sourced_from: Option<PathBuf>,
    /// 1-based line of the including directive.
    pub line: Option<usize>,
    /// 0 for the main config, 1 for a direct include, and so on.
    pub depth: usize,
    pub bytes: u64,
    pub readable: bool,
    /// Why the file could not be read, when it could not.
    pub problem: Option<String>,
}

/// An include directive whose target could not be resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandMissingSource {
    /// The target exactly as written in the config.
    pub raw: String,
    pub included_from: PathBuf,
    pub line: usize,
    /// Where SysDeck looked, or why the directive is unsupported.
    pub reason: String,
}

/// Discovered roots, the selected main config, and every readable include.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandConfigTree {
    pub roots: Vec<ConfigRoot>,
    pub main_config: Option<PathBuf>,
    pub format: Option<HyprlandConfigFormat>,
    /// Main config first, then included files in the order they were reached.
    pub files: Vec<HyprlandConfigFile>,
    pub missing_sources: Vec<HyprlandMissingSource>,
    /// Includes that were skipped (globs, cycles, depth) and discovery notes.
    pub warnings: Vec<String>,
}

/// Which construct pulled a file in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SourceKind {
    Classic,
    Require,
    DoFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SourceDirective {
    line: usize,
    raw: String,
    kind: SourceKind,
}

/// Finds user and system Hyprland config roots that actually exist.
pub fn discover_config_roots(host: &dyn HyprlandHost) -> Vec<ConfigRoot> {
    let mut roots = Vec::new();

    if let Some(config_home) = host.config_home() {
        let user_dir = config_home.join("hypr");
        if host.is_dir(&user_dir) {
            roots.push(ConfigRoot {
                id: "hyprland-user".to_string(),
                label: "Hyprland (~/.config/hypr)".to_string(),
                path: user_dir,
                read_only: false,
            });
        }
    }

    let system_dir = PathBuf::from("/etc/hypr");
    if host.is_dir(&system_dir) {
        roots.push(ConfigRoot {
            id: "hyprland-system".to_string(),
            label: "Hyprland system (/etc/hypr)".to_string(),
            path: system_dir,
            read_only: true,
        });
    }

    roots
}

/// Returns the first main config found, user roots before system roots.
///
/// `hyprland.conf` is preferred when both main files exist in one root; that
/// ambiguity is reported by [`load_config_tree`] instead of being hidden.
pub fn find_main_config(host: &dyn HyprlandHost) -> Option<PathBuf> {
    for root in discover_config_roots(host) {
        for name in [CLASSIC_MAIN, LUA_MAIN] {
            let candidate = root.path.join(name);
            if host.exists(&candidate) {
                return Some(candidate);
            }
        }
    }
    None
}

/// Discovers roots, selects the main config, and reads the whole include chain.
///
/// Pass `None` to use automatic discovery, or a path to inspect one file.
pub fn load_config_tree(host: &dyn HyprlandHost, main: Option<&Path>) -> HyprlandConfigTree {
    let roots = discover_config_roots(host);
    let mut tree = HyprlandConfigTree {
        roots,
        ..HyprlandConfigTree::default()
    };

    if tree.roots.is_empty() {
        tree.warnings.push(
            "No Hyprland configuration directory was found (looked for $XDG_CONFIG_HOME/hypr and /etc/hypr).".to_string(),
        );
    }

    let selected = match main {
        Some(path) => Some(path.to_path_buf()),
        None => find_main_config(host),
    };

    let Some(selected) = selected else {
        tree.warnings.push(format!(
            "No main config was found: neither {CLASSIC_MAIN} nor {LUA_MAIN} exists in the discovered roots."
        ));
        return tree;
    };

    tree.main_config = Some(selected.clone());
    tree.format = Some(HyprlandConfigFormat::from_path(&selected));

    if let Some(parent) = selected.parent() {
        let classic = parent.join(CLASSIC_MAIN);
        let lua = parent.join(LUA_MAIN);
        if host.exists(&classic) && host.exists(&lua) {
            tree.warnings.push(format!(
                "Both {CLASSIC_MAIN} and {LUA_MAIN} exist in {}; SysDeck inspected {}. Confirm which one your Hyprland version loads.",
                parent.display(),
                selected.display()
            ));
        }
    }

    let mut visited = Vec::new();
    let mut stack = Vec::new();
    walk(
        host,
        &selected,
        None,
        None,
        0,
        &mut tree,
        &mut visited,
        &mut stack,
    );

    tree
}

#[allow(clippy::too_many_arguments)]
fn walk(
    host: &dyn HyprlandHost,
    path: &Path,
    sourced_from: Option<&Path>,
    line: Option<usize>,
    depth: usize,
    tree: &mut HyprlandConfigTree,
    visited: &mut Vec<PathBuf>,
    stack: &mut Vec<PathBuf>,
) {
    if depth > MAX_SOURCE_DEPTH {
        tree.warnings.push(format!(
            "Stopped following includes at {} because the chain is deeper than {MAX_SOURCE_DEPTH} files.",
            path.display()
        ));
        return;
    }

    if stack.iter().any(|entry| entry == path) {
        tree.warnings.push(format!(
            "Source cycle detected: {} is included from within itself; it is shown once.",
            path.display()
        ));
        return;
    }

    if visited.iter().any(|entry| entry == path) {
        // Already included from elsewhere: list it once instead of duplicating
        // every entry it contains.
        return;
    }
    visited.push(path.to_path_buf());

    let format = HyprlandConfigFormat::from_path(path);
    let content = match host.read_to_string(path) {
        Ok(content) => content,
        Err(err) => {
            tree.files.push(HyprlandConfigFile {
                path: path.to_path_buf(),
                format,
                sourced_from: sourced_from.map(Path::to_path_buf),
                line,
                depth,
                bytes: host.file_size(path).unwrap_or(0),
                readable: false,
                problem: Some(err.to_string()),
            });
            return;
        }
    };

    tree.files.push(HyprlandConfigFile {
        path: path.to_path_buf(),
        format,
        sourced_from: sourced_from.map(Path::to_path_buf),
        line,
        depth,
        bytes: content.len() as u64,
        readable: true,
        problem: None,
    });

    let directives = find_sources(&content, format);
    stack.push(path.to_path_buf());

    for directive in directives {
        let resolved = match resolve_directive(host, &directive, path, format) {
            Ok(resolved) => resolved,
            Err(reason) => {
                tree.warnings
                    .push(format!("{}:{}: {reason}", path.display(), directive.line));
                continue;
            }
        };

        if !host.exists(&resolved) {
            tree.missing_sources.push(HyprlandMissingSource {
                raw: directive.raw.clone(),
                included_from: path.to_path_buf(),
                line: directive.line,
                reason: format!("{} does not exist", resolved.display()),
            });
            continue;
        }

        walk(
            host,
            &resolved,
            Some(path),
            Some(directive.line),
            depth + 1,
            tree,
            visited,
            stack,
        );
    }

    stack.pop();
}

fn find_sources(content: &str, format: HyprlandConfigFormat) -> Vec<SourceDirective> {
    match format {
        HyprlandConfigFormat::Classic => classic_sources(content),
        HyprlandConfigFormat::Lua => lua_sources(content),
    }
}

fn classic_sources(content: &str) -> Vec<SourceDirective> {
    let mut directives = Vec::new();

    for (index, raw) in content.lines().enumerate() {
        let line = strip_classic_comment(raw);
        let trimmed = line.trim();
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if key.trim() != "source" {
            continue;
        }
        let raw_target = unquote(value.trim()).trim().to_string();
        if raw_target.is_empty() {
            continue;
        }
        directives.push(SourceDirective {
            line: index + 1,
            raw: raw_target,
            kind: SourceKind::Classic,
        });
    }

    directives
}

fn lua_sources(content: &str) -> Vec<SourceDirective> {
    let mut directives = Vec::new();

    for (index, raw) in content.lines().enumerate() {
        let code = strip_lua_comment(raw);
        for (kind, name) in [
            (SourceKind::Require, "require"),
            (SourceKind::DoFile, "dofile"),
        ] {
            for target in lua_call_arguments(&code, name) {
                let target = target.trim().to_string();
                if !target.is_empty() {
                    directives.push(SourceDirective {
                        line: index + 1,
                        raw: target,
                        kind,
                    });
                }
            }
        }
    }

    directives
}

/// Extracts the first string argument of every `name(...)` / `name "..."` call.
fn lua_call_arguments(line: &str, name: &str) -> Vec<String> {
    let mut arguments = Vec::new();
    let mut search_from = 0;

    while let Some(offset) = line[search_from..].find(name) {
        let start = search_from + offset;
        search_from = start + name.len();

        let before_is_ident = line[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        let after_is_ident = line[start + name.len()..]
            .chars()
            .next()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if before_is_ident || after_is_ident {
            continue;
        }

        let rest = line[start + name.len()..].trim_start();
        let rest = rest.strip_prefix('(').map(str::trim_start).unwrap_or(rest);
        if let Some(argument) = first_quoted_string(rest) {
            arguments.push(argument);
        }
    }

    arguments
}

fn first_quoted_string(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let quote = chars.next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }

    let mut value = String::new();
    let mut escaped = false;
    for c in chars {
        if escaped {
            value.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == quote {
            return Some(value);
        }
        value.push(c);
    }

    None
}

fn resolve_directive(
    host: &dyn HyprlandHost,
    directive: &SourceDirective,
    including: &Path,
    format: HyprlandConfigFormat,
) -> Result<PathBuf, String> {
    let expanded = expand_variables(host, unquote(&directive.raw).trim())?;
    if expanded.is_empty() {
        return Err("the include directive has an empty path".to_string());
    }
    if expanded.contains('*') || expanded.contains('?') {
        return Err(format!(
            "the include pattern `{expanded}` uses a glob, which SysDeck does not expand; list the files explicitly to inspect them"
        ));
    }

    let parent = including.parent().unwrap_or(Path::new("."));
    let hypr_dir = host.config_home().map(|home| home.join("hypr"));
    let path = PathBuf::from(&expanded);
    let is_require = format == HyprlandConfigFormat::Lua
        && directive.kind == SourceKind::Require
        && path.extension().is_none();

    let candidates: Vec<PathBuf> = if is_require {
        let mut candidates = vec![
            parent.join(format!("{expanded}.lua")),
            parent.join(&expanded).join("init.lua"),
        ];
        if let Some(dir) = &hypr_dir {
            candidates.push(dir.join(format!("{expanded}.lua")));
            candidates.push(dir.join(&expanded).join("init.lua"));
        }
        candidates
    } else if path.is_absolute() {
        vec![path]
    } else {
        let mut candidates = vec![parent.join(&path)];
        if let Some(dir) = &hypr_dir {
            let fallback = dir.join(&path);
            if fallback != candidates[0] {
                candidates.push(fallback);
            }
        }
        candidates
    };

    if let Some(found) = candidates.iter().find(|candidate| host.exists(candidate)) {
        return Ok(found.clone());
    }

    Ok(candidates
        .first()
        .cloned()
        .unwrap_or_else(|| PathBuf::from(expanded)))
}

fn expand_variables(host: &dyn HyprlandHost, raw: &str) -> Result<String, String> {
    let config_home = host.config_home();
    let mut expanded = raw.to_string();

    if let Some(home) = host.home_dir() {
        let home = home.display().to_string();
        expanded = expanded.replace("${HOME}", &home).replace("$HOME", &home);
    }

    if let Some(config_home) = config_home {
        let config_home = config_home.display().to_string();
        expanded = expanded
            .replace("${XDG_CONFIG_HOME}", &config_home)
            .replace("$XDG_CONFIG_HOME", &config_home);
    }

    if let Some(rest) = expanded.strip_prefix('~') {
        let home = host
            .home_dir()
            .ok_or_else(|| "cannot expand `~` because $HOME is not set".to_string())?;
        let rest = rest.strip_prefix('/').unwrap_or(rest);
        expanded = home.join(rest).display().to_string();
    }

    if expanded.contains('$') {
        return Err(format!(
            "the include path `{raw}` uses a variable SysDeck cannot expand (only $HOME and $XDG_CONFIG_HOME are supported)"
        ));
    }

    Ok(expanded)
}

fn unquote(value: &str) -> &str {
    let trimmed = value.trim();
    for quote in ['"', '\''] {
        if trimmed.len() >= 2 && trimmed.starts_with(quote) && trimmed.ends_with(quote) {
            return &trimmed[1..trimmed.len() - 1];
        }
    }
    trimmed
}

pub(crate) fn strip_classic_comment(line: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;

    for c in line.chars() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quote.is_some() {
            out.push(c);
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if c == active {
                quote = None;
            }
            out.push(c);
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            out.push(c);
            continue;
        }
        if c == '#' {
            break;
        }
        out.push(c);
    }

    out
}

pub(crate) fn strip_lua_comment(line: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut chars = line.chars().peekable();

    while let Some(c) = chars.next() {
        if escaped {
            out.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quote.is_some() {
            out.push(c);
            escaped = true;
            continue;
        }
        if let Some(active) = quote {
            if c == active {
                quote = None;
            }
            out.push(c);
            continue;
        }
        if c == '"' || c == '\'' {
            quote = Some(c);
            out.push(c);
            continue;
        }
        if c == '-' && chars.peek() == Some(&'-') {
            break;
        }
        out.push(c);
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::FixtureHyprlandHost;

    fn classic_host() -> FixtureHyprlandHost {
        FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "# main\nsource = ~/.config/hypr/colors.conf\nmonitor = eDP-1, preferred, auto, 1\n",
            )
            .file(
                "/home/fixture/.config/hypr/colors.conf",
                "$accent = rgb(1a1a1a)\nsource = ./binds.conf\n",
            )
            .file(
                "/home/fixture/.config/hypr/binds.conf",
                "bind = SUPER, Q, exec, kitty\n",
            )
    }

    #[test]
    fn discovers_the_user_root_and_main_config() {
        let host = classic_host();

        let roots = discover_config_roots(&host);
        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].id, "hyprland-user");
        assert!(!roots[0].read_only);

        assert_eq!(
            find_main_config(&host),
            Some(PathBuf::from("/home/fixture/.config/hypr/hyprland.conf"))
        );
    }

    #[test]
    fn follows_tilde_and_relative_includes_with_their_origin() {
        let tree = load_config_tree(&classic_host(), None);

        assert_eq!(
            tree.main_config,
            Some(PathBuf::from("/home/fixture/.config/hypr/hyprland.conf"))
        );
        assert_eq!(tree.format, Some(HyprlandConfigFormat::Classic));
        assert_eq!(tree.files.len(), 3, "main plus two includes");

        assert_eq!(tree.files[0].depth, 0);
        assert!(tree.files[0].sourced_from.is_none());

        assert_eq!(
            tree.files[1].path,
            PathBuf::from("/home/fixture/.config/hypr/colors.conf")
        );
        assert_eq!(tree.files[1].depth, 1);
        assert_eq!(tree.files[1].line, Some(2));
        assert_eq!(
            tree.files[1].sourced_from,
            Some(PathBuf::from("/home/fixture/.config/hypr/hyprland.conf"))
        );

        assert_eq!(
            tree.files[2].path,
            PathBuf::from("/home/fixture/.config/hypr/binds.conf")
        );
        assert_eq!(tree.files[2].depth, 2);
        assert_eq!(tree.files[2].line, Some(2));
    }

    #[test]
    fn reports_missing_includes_instead_of_dropping_them() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "source = missing-colors.conf\n",
            );

        let tree = load_config_tree(&host, None);

        assert_eq!(tree.files.len(), 1);
        assert_eq!(tree.missing_sources.len(), 1);
        assert_eq!(tree.missing_sources[0].raw, "missing-colors.conf");
        assert_eq!(tree.missing_sources[0].line, 1);
        assert!(tree.missing_sources[0].reason.contains("does not exist"));
    }

    #[test]
    fn detects_source_cycles() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "source = a.conf\n",
            )
            .file("/home/fixture/.config/hypr/a.conf", "source = b.conf\n")
            .file(
                "/home/fixture/.config/hypr/b.conf",
                "source = a.conf\nsource = hyprland.conf\n",
            );

        let tree = load_config_tree(&host, None);

        assert_eq!(tree.files.len(), 3, "each file is listed once");
        assert!(
            tree.warnings
                .iter()
                .any(|warning| warning.contains("Source cycle detected")),
            "{:?}",
            tree.warnings
        );
    }

    #[test]
    fn does_not_expand_globs_and_says_so() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "source = conf.d/*.conf\n",
            );

        let tree = load_config_tree(&host, None);

        assert_eq!(tree.files.len(), 1);
        assert!(
            tree.warnings.iter().any(|warning| warning.contains("glob")),
            "{:?}",
            tree.warnings
        );
    }

    #[test]
    fn resolves_lua_requires_to_lua_files() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.lua",
                "-- main\nlocal colors = require(\"colors\")\nlocal binds = require 'binds'\n",
            )
            .file(
                "/home/fixture/.config/hypr/colors.lua",
                "return { accent = \"rgb(1a1a1a)\" }\n",
            )
            .file(
                "/home/fixture/.config/hypr/binds/init.lua",
                "hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))\n",
            );

        let tree = load_config_tree(&host, None);

        assert_eq!(tree.format, Some(HyprlandConfigFormat::Lua));
        assert_eq!(tree.files.len(), 3);
        assert_eq!(
            tree.files[1].path,
            PathBuf::from("/home/fixture/.config/hypr/colors.lua")
        );
        assert_eq!(
            tree.files[2].path,
            PathBuf::from("/home/fixture/.config/hypr/binds/init.lua")
        );
        assert!(
            tree.missing_sources.is_empty(),
            "{:?}",
            tree.missing_sources
        );
    }

    #[test]
    fn finds_a_lua_main_config_when_no_classic_file_exists() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file("/home/fixture/.config/hypr/hyprland.lua", "-- lua config\n");

        assert_eq!(
            find_main_config(&host),
            Some(PathBuf::from("/home/fixture/.config/hypr/hyprland.lua"))
        );
    }

    #[test]
    fn warns_when_both_main_files_exist() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file("/home/fixture/.config/hypr/hyprland.conf", "")
            .file("/home/fixture/.config/hypr/hyprland.lua", "");

        let tree = load_config_tree(&host, None);

        assert!(
            tree.warnings
                .iter()
                .any(|warning| warning.contains("Both hyprland.conf")),
            "{:?}",
            tree.warnings
        );
    }

    #[test]
    fn honors_a_custom_config_home() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .with_config_home("/home/fixture/config")
            .dir("/home/fixture/config/hypr")
            .file(
                "/home/fixture/config/hypr/hyprland.conf",
                "monitor = , preferred, auto, 1\n",
            );

        let tree = load_config_tree(&host, None);

        assert_eq!(
            tree.main_config,
            Some(PathBuf::from("/home/fixture/config/hypr/hyprland.conf"))
        );
    }

    #[test]
    fn reports_an_unreadable_config_without_failing() {
        // The path exists (as a directory) but has no readable contents, which is
        // how the fixture host models a permission failure.
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .dir("/home/fixture/.config/hypr/locked.conf");

        let tree = load_config_tree(
            &host,
            Some(Path::new("/home/fixture/.config/hypr/locked.conf")),
        );

        assert_eq!(tree.files.len(), 1);
        assert!(!tree.files[0].readable);
        assert!(tree.files[0].problem.is_some());
    }

    #[test]
    fn discovers_nothing_on_a_host_without_config() {
        let host = FixtureHyprlandHost::new("/home/fixture");

        let tree = load_config_tree(&host, None);

        assert!(tree.roots.is_empty());
        assert!(tree.main_config.is_none());
        assert!(tree.files.is_empty());
        assert!(tree
            .warnings
            .iter()
            .any(|warning| warning.contains("No Hyprland configuration directory")));
    }

    #[test]
    fn finds_the_system_root_too() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/etc/hypr")
            .file(
                "/etc/hypr/hyprland.conf",
                "monitor = , preferred, auto, 1\n",
            );

        let roots = discover_config_roots(&host);

        assert_eq!(roots.len(), 1);
        assert_eq!(roots[0].id, "hyprland-system");
        assert!(roots[0].read_only);
    }
}
