//! Recognition of the common Hyprland configuration sections.
//!
//! Hyprland configs are not organized in the same way across formats:
//!
//! | Section | Classic (`hyprland.conf`) | Lua (`hyprland.lua`) |
//! | :--- | :--- | :--- |
//! | Keybindings | `bind* = ...` | `hl.bind(...)` |
//! | Monitors | `monitor = ...` | `hl.monitor(...)` |
//! | Animations | `animation = ...`, `animations { ... }` | `hl.animation(...)` |
//! | Window rules | `windowrule`/`windowrulev2`/`layerrule` | `hl.window_rule(...)`, `hl.layer_rule(...)` |
//!
//! Recognition is keyword-based and read-only. Anything not listed above is left
//! alone; the module never guesses that an unknown key is a typo.
//!
//! Limitation: a Lua call spread over several lines is reported at its opening
//! line, with the text of that line only.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::config::{self, HyprlandConfigFormat, HyprlandConfigTree};
use crate::host::HyprlandHost;

/// The common sections SysDeck can summarize.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HyprlandSection {
    Keybindings,
    Monitors,
    Animations,
    WindowRules,
}

impl HyprlandSection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keybindings => "Keybindings",
            Self::Monitors => "Monitors",
            Self::Animations => "Animations",
            Self::WindowRules => "Window rules",
        }
    }
}

/// One recognized line, with the file and line it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandEntry {
    pub section: HyprlandSection,
    pub file: PathBuf,
    pub line: usize,
    /// The line as written, trimmed (comments removed for classic configs).
    pub text: String,
}

/// Recognized entries grouped by section.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HyprlandSummary {
    pub keybindings: Vec<HyprlandEntry>,
    pub monitors: Vec<HyprlandEntry>,
    pub animations: Vec<HyprlandEntry>,
    pub window_rules: Vec<HyprlandEntry>,
    /// Files whose contents were scanned (read failures are not counted).
    pub scanned_files: usize,
    /// Explanations for anything that could not be scanned.
    pub notes: Vec<String>,
}

impl HyprlandSummary {
    pub fn total(&self) -> usize {
        self.keybindings.len()
            + self.monitors.len()
            + self.animations.len()
            + self.window_rules.len()
    }
}

/// Reads every discovered config file and groups its recognized entries.
///
/// Only files already listed in `tree` are read; this never follows includes
/// itself and never writes anything.
pub fn summarize(host: &dyn HyprlandHost, tree: &HyprlandConfigTree) -> HyprlandSummary {
    let mut summary = HyprlandSummary::default();

    for file in &tree.files {
        if !file.readable {
            continue;
        }

        let content = match host.read_to_string(&file.path) {
            Ok(content) => content,
            Err(err) => {
                summary.notes.push(format!(
                    "Could not read {} while summarizing: {err}",
                    file.path.display()
                ));
                continue;
            }
        };

        summary.scanned_files += 1;
        match file.format {
            HyprlandConfigFormat::Classic => scan_classic(&file.path, &content, &mut summary),
            HyprlandConfigFormat::Lua => scan_lua(&file.path, &content, &mut summary),
        }
    }

    if summary.scanned_files == 0 {
        summary
            .notes
            .push("No readable Hyprland config file was available to summarize.".to_string());
    }

    summary
}

fn entry(section: HyprlandSection, file: &Path, line: usize, text: &str) -> HyprlandEntry {
    HyprlandEntry {
        section,
        file: file.to_path_buf(),
        line,
        text: text.trim().to_string(),
    }
}

fn push(summary: &mut HyprlandSummary, entry: HyprlandEntry) {
    match entry.section {
        HyprlandSection::Keybindings => summary.keybindings.push(entry),
        HyprlandSection::Monitors => summary.monitors.push(entry),
        HyprlandSection::Animations => summary.animations.push(entry),
        HyprlandSection::WindowRules => summary.window_rules.push(entry),
    }
}

fn scan_classic(path: &Path, content: &str, summary: &mut HyprlandSummary) {
    let mut blocks: Vec<String> = Vec::new();

    for (index, raw) in content.lines().enumerate() {
        let line_number = index + 1;
        let line = config::strip_classic_comment(raw);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed == "}" {
            blocks.pop();
            continue;
        }

        if trimmed.ends_with('{') {
            let keyword = trimmed
                .trim_end_matches('{')
                .trim()
                .trim_end_matches('=')
                .trim();
            if keyword.eq_ignore_ascii_case("animations") {
                push(
                    summary,
                    entry(HyprlandSection::Animations, path, line_number, trimmed),
                );
            }
            blocks.push(keyword.to_ascii_lowercase());
            continue;
        }

        let Some((key, _value)) = trimmed.split_once('=') else {
            continue;
        };
        let keyword = key.trim().to_ascii_lowercase();
        if keyword.is_empty() {
            continue;
        }

        let section = if keyword.starts_with("bind") {
            Some(HyprlandSection::Keybindings)
        } else if keyword == "monitor" {
            Some(HyprlandSection::Monitors)
        } else if keyword == "animation" || blocks.iter().any(|block| block == "animations") {
            Some(HyprlandSection::Animations)
        } else if matches!(
            keyword.as_str(),
            "windowrule" | "windowrulev2" | "layerrule" | "layerrulev2"
        ) {
            Some(HyprlandSection::WindowRules)
        } else {
            None
        };

        if let Some(section) = section {
            push(summary, entry(section, path, line_number, trimmed));
        }
    }
}

fn scan_lua(path: &Path, content: &str, summary: &mut HyprlandSummary) {
    for (index, raw) in content.lines().enumerate() {
        let line_number = index + 1;
        let code = config::strip_lua_comment(raw);
        let trimmed = code.trim();
        if trimmed.is_empty() {
            continue;
        }

        let section = if lua_calls(&code, "hl.bind") {
            Some(HyprlandSection::Keybindings)
        } else if lua_calls(&code, "hl.monitor") {
            Some(HyprlandSection::Monitors)
        } else if lua_calls(&code, "hl.animation") {
            Some(HyprlandSection::Animations)
        } else if lua_calls(&code, "hl.window_rule")
            || lua_calls(&code, "hl.windowrule")
            || lua_calls(&code, "hl.layer_rule")
        {
            Some(HyprlandSection::WindowRules)
        } else {
            None
        };

        if let Some(section) = section {
            push(summary, entry(section, path, line_number, trimmed));
        }
    }
}

/// Whether `line` calls `name`, e.g. `hl.bind(` or `hl.bind (`.
///
/// Comments are stripped first so a commented-out call is never counted.
fn lua_calls(line: &str, name: &str) -> bool {
    let line = config::strip_lua_comment(line);
    let mut search_from = 0;

    while let Some(offset) = line[search_from..].find(name) {
        let start = search_from + offset;
        search_from = start + name.len();

        let before_is_ident = line[..start]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_');
        if before_is_ident {
            continue;
        }

        let rest = line[start + name.len()..].trim_start();
        if rest.starts_with('(') {
            return true;
        }
    }

    false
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
                "\
$mainMod = SUPER
general {
    gaps_in = 5
}
monitor = eDP-1, 2560x1600@165, 0x0, 1
monitor = HDMI-A-1, preferred, auto, 1
animations {
    enabled = true
}
animation = windows, 1, 5, easeOut, popin 80%
bind = $mainMod, Q, exec, kitty
binde = $mainMod, L, exec, hyprlock
windowrule = float, ^(pavucontrol)$
windowrulev2 = workspace special silent, class:^(spotify)$
layerrule = blur, waybar
# bind = SUPER, X, exec, commented-out
",
            )
    }

    #[test]
    fn recognizes_the_common_classic_sections() {
        let host = classic_host();
        let tree = crate::config::load_config_tree(&host, None);
        let summary = summarize(&host, &tree);

        assert_eq!(summary.scanned_files, 1);
        assert_eq!(summary.keybindings.len(), 2);
        assert_eq!(summary.monitors.len(), 2);
        assert_eq!(
            summary.animations.len(),
            3,
            "the block opener, the setting inside it, and the animation line"
        );
        assert_eq!(summary.window_rules.len(), 3);
        assert_eq!(summary.total(), 10);

        assert_eq!(summary.keybindings[0].line, 11);
        assert!(summary.keybindings[0]
            .text
            .starts_with("bind = $mainMod, Q"));
        assert_eq!(summary.monitors[0].line, 5);
        assert_eq!(summary.monitors[1].line, 6);
        assert_eq!(summary.window_rules[2].line, 15);
        assert_eq!(summary.animations[0].line, 7);
    }

    #[test]
    fn includes_entries_from_sourced_files() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "source = binds.conf\n",
            )
            .file(
                "/home/fixture/.config/hypr/binds.conf",
                "bind = SUPER, Return, exec, kitty\n",
            );

        let tree = crate::config::load_config_tree(&host, None);
        let summary = summarize(&host, &tree);

        assert_eq!(summary.scanned_files, 2);
        assert_eq!(summary.keybindings.len(), 1);
        assert_eq!(
            summary.keybindings[0].file,
            PathBuf::from("/home/fixture/.config/hypr/binds.conf")
        );
    }

    #[test]
    fn ignores_unknown_settings_and_comments() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.conf",
                "decoration {\n    rounding = 8\n}\n# bind = SUPER, X, exec, commented\nlibinput {\n    natural_scroll = true\n}\n",
            );

        let tree = crate::config::load_config_tree(&host, None);
        let summary = summarize(&host, &tree);

        assert_eq!(summary.total(), 0);
        assert_eq!(summary.scanned_files, 1);
    }

    #[test]
    fn recognizes_lua_sections() {
        let host = FixtureHyprlandHost::new("/home/fixture")
            .dir("/home/fixture/.config/hypr")
            .file(
                "/home/fixture/.config/hypr/hyprland.lua",
                "\
hl.config({ cursor = { no_hardware_cursors = true } })
hl.monitor({ output = \"\", mode = \"preferred\", position = \"auto\", scale = 1 })
hl.animation({ leaf = \"windows\", enabled = true, speed = 5 })
hl.bind(\"SUPER + Q\", hl.dsp.exec_cmd(\"kitty\"))
local rule = hl.window_rule({ match = { class = \"pavucontrol\" }, float = true })
-- hl.bind(\"SUPER + X\", hl.dsp.exec_cmd(\"commented\"))
hl.layer_rule({ match = { namespace = \"waybar\" }, blur = true })
",
            );

        let tree = crate::config::load_config_tree(&host, None);
        let summary = summarize(&host, &tree);

        assert_eq!(summary.scanned_files, 1);
        assert_eq!(summary.keybindings.len(), 1);
        assert_eq!(summary.monitors.len(), 1);
        assert_eq!(summary.animations.len(), 1);
        assert_eq!(summary.window_rules.len(), 2);
    }

    #[test]
    fn does_not_match_similar_lua_identifiers() {
        assert!(lua_calls("hl.bind(\"SUPER + Q\", x)", "hl.bind"));
        assert!(lua_calls("hl.bind (x)", "hl.bind"));
        assert!(!lua_calls("hl.binding(x)", "hl.bind"));
        assert!(!lua_calls("my_hl.bind(x)", "hl.bind"));
        assert!(!lua_calls("-- hl.bind(x)", "hl.bind"));
    }

    #[test]
    fn reports_when_no_files_are_readable() {
        let host = FixtureHyprlandHost::new("/home/fixture");
        let tree = crate::config::load_config_tree(&host, None);
        let summary = summarize(&host, &tree);

        assert_eq!(summary.scanned_files, 0);
        assert!(summary
            .notes
            .iter()
            .any(|note| note.contains("No readable Hyprland config file")));
    }

    #[test]
    fn section_labels_are_stable() {
        assert_eq!(HyprlandSection::Keybindings.label(), "Keybindings");
        assert_eq!(HyprlandSection::Monitors.label(), "Monitors");
        assert_eq!(HyprlandSection::Animations.label(), "Animations");
        assert_eq!(HyprlandSection::WindowRules.label(), "Window rules");
    }
}
