//! Read-only line diff used by the change preview.
//!
//! The preview is strictly informational: nothing here reads from or writes to
//! the filesystem. Callers supply both sides as in-memory text.
//!
//! Guarantees:
//! - line endings (`CRLF`, `CR`, `LF`) are normalized to `LF` before comparing,
//!   so a Windows-style file does not show every line as changed;
//! - a difference limited to the final newline is reported separately instead of
//!   being silently ignored;
//! - the comparison is bounded: inputs over [`MAX_DIFF_LINES`] are reported as
//!   truncated, and a middle section too large for the LCS table falls back to a
//!   coarse whole-block diff.

use std::path::PathBuf;

use serde::Serialize;

use crate::fs::normalize_line_endings_to_lf;

/// Hard cap on lines compared per side; bigger inputs are not compared line by line.
pub const MAX_DIFF_LINES: usize = 20_000;

/// Upper bound on LCS table cells; a larger middle falls back to a coarse block diff.
const MAX_LCS_CELLS: usize = 4_000_000;

/// How one row differs between the base and the compared content.
#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DiffLineKind {
    /// Present on both sides with the same text.
    Equal,
    /// Only in the compared content.
    Added,
    /// Only in the base content.
    Removed,
    /// A removed line paired with an added line in the same replacement block.
    Modified,
}

/// One row of a side-by-side diff preview.
///
/// `old_text` is the base-side text and `new_text` the compared-side text. For
/// [`DiffLineKind::Equal`] rows only `old_text` is set; the UI reuses it for
/// both columns.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffLine {
    pub kind: DiffLineKind,
    /// 1-based line number in the base content.
    pub old_line: Option<usize>,
    /// 1-based line number in the compared content.
    pub new_line: Option<usize>,
    pub old_text: Option<String>,
    pub new_text: Option<String>,
}

/// Result of comparing two in-memory text buffers.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffResult {
    /// Rows to display. Empty when the two sides have no line changes at all.
    pub lines: Vec<DiffLine>,
    pub added: usize,
    pub removed: usize,
    pub modified: usize,
    pub unchanged: usize,
    /// True when both sides are equal, including the final newline.
    pub identical: bool,
    /// True when the only difference is whether the content ends with a newline.
    pub trailing_newline_changed: bool,
    /// True when the change block was too large for a line-level diff.
    pub coarse: bool,
    /// True when the input exceeded [`MAX_DIFF_LINES`] and was not diffed.
    pub truncated: bool,
}

/// One side of a [`DiffPreview`]: a user-facing label, the text, and warnings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffSide {
    pub label: String,
    pub text: String,
    pub warnings: Vec<String>,
}

impl DiffSide {
    pub fn new(label: impl Into<String>, text: impl Into<String>, warnings: Vec<String>) -> Self {
        Self {
            label: label.into(),
            text: text.into(),
            warnings,
        }
    }
}

/// A read-only preview of how `compare` differs from `base`.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DiffPreview {
    pub path: PathBuf,
    pub base_label: String,
    pub compare_label: String,
    pub base_warnings: Vec<String>,
    pub compare_warnings: Vec<String>,
    pub result: DiffResult,
}

impl DiffPreview {
    pub fn new(path: PathBuf, base: DiffSide, compare: DiffSide) -> Self {
        Self {
            path,
            result: diff_text(&base.text, &compare.text),
            base_label: base.label,
            compare_label: compare.label,
            base_warnings: base.warnings,
            compare_warnings: compare.warnings,
        }
    }
}

#[derive(Debug)]
enum Raw {
    Equal(usize, usize),
    Removed(usize),
    Added(usize),
}

/// Compares two text buffers line by line without touching the filesystem.
pub fn diff_text(old: &str, new: &str) -> DiffResult {
    let old_norm = normalize_line_endings_to_lf(old);
    let new_norm = normalize_line_endings_to_lf(new);
    let old_lines: Vec<&str> = old_norm.lines().collect();
    let new_lines: Vec<&str> = new_norm.lines().collect();
    let trailing_newline_differs = old_norm.ends_with('\n') != new_norm.ends_with('\n');

    if old_lines.len() > MAX_DIFF_LINES || new_lines.len() > MAX_DIFF_LINES {
        return DiffResult {
            lines: Vec::new(),
            added: 0,
            removed: 0,
            modified: 0,
            unchanged: 0,
            identical: false,
            trailing_newline_changed: false,
            coarse: true,
            truncated: true,
        };
    }

    // Shrink the problem first: common leading/trailing lines rarely change.
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }

    let max_suffix = old_lines.len().min(new_lines.len()) - prefix;
    let mut suffix = 0;
    while suffix < max_suffix
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let mid_old = &old_lines[prefix..old_lines.len() - suffix];
    let mid_new = &new_lines[prefix..new_lines.len() - suffix];

    let mut raw: Vec<Raw> = Vec::with_capacity(prefix + mid_old.len() + mid_new.len() + suffix);
    for index in 0..prefix {
        raw.push(Raw::Equal(index, index));
    }

    let mut coarse = false;
    match middle_raw(mid_old, mid_new) {
        Some(middle) => raw.extend(middle.into_iter().map(|op| match op {
            Raw::Equal(i, j) => Raw::Equal(i + prefix, j + prefix),
            Raw::Removed(i) => Raw::Removed(i + prefix),
            Raw::Added(j) => Raw::Added(j + prefix),
        })),
        None => {
            coarse = true;
            for i in 0..mid_old.len() {
                raw.push(Raw::Removed(i + prefix));
            }
            for j in 0..mid_new.len() {
                raw.push(Raw::Added(j + prefix));
            }
        }
    }

    for offset in 0..suffix {
        raw.push(Raw::Equal(
            old_lines.len() - suffix + offset,
            new_lines.len() - suffix + offset,
        ));
    }

    let lines = assemble(raw, &old_lines, &new_lines, !coarse);

    let mut added = 0;
    let mut removed = 0;
    let mut modified = 0;
    let mut unchanged = 0;
    for line in &lines {
        match line.kind {
            DiffLineKind::Equal => unchanged += 1,
            DiffLineKind::Added => added += 1,
            DiffLineKind::Removed => removed += 1,
            DiffLineKind::Modified => modified += 1,
        }
    }

    let has_line_changes = added + removed + modified > 0;
    let trailing_newline_changed = !has_line_changes && trailing_newline_differs;
    let identical = !has_line_changes && !trailing_newline_differs;

    DiffResult {
        lines: if has_line_changes { lines } else { Vec::new() },
        added,
        removed,
        modified,
        unchanged,
        identical,
        trailing_newline_changed,
        coarse,
        truncated: false,
    }
}

/// Line-level LCS diff of the middle section; `None` when it is too large.
fn middle_raw(a: &[&str], b: &[&str]) -> Option<Vec<Raw>> {
    let (m, n) = (a.len(), b.len());
    if m == 0 {
        return Some((0..n).map(Raw::Added).collect());
    }
    if n == 0 {
        return Some((0..m).map(Raw::Removed).collect());
    }
    if m.saturating_mul(n) > MAX_LCS_CELLS {
        return None;
    }

    let width = n + 1;
    let mut table = vec![0u32; (m + 1) * width];
    for i in 1..=m {
        for j in 1..=n {
            let above = table[(i - 1) * width + j];
            let left = table[i * width + (j - 1)];
            table[i * width + j] = if a[i - 1] == b[j - 1] {
                table[(i - 1) * width + (j - 1)] + 1
            } else {
                above.max(left)
            };
        }
    }

    let mut ops = Vec::with_capacity(m + n);
    let (mut i, mut j) = (m, n);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && a[i - 1] == b[j - 1] {
            ops.push(Raw::Equal(i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if j > 0 && (i == 0 || table[i * width + (j - 1)] >= table[(i - 1) * width + j]) {
            ops.push(Raw::Added(j - 1));
            j -= 1;
        } else {
            ops.push(Raw::Removed(i - 1));
            i -= 1;
        }
    }
    ops.reverse();
    Some(ops)
}

/// Turns raw operations into display rows, optionally pairing replacement blocks as modified.
///
/// Pairing is positional within one change block (removed line 1 with added line
/// 1, and so on). Common prefix/suffix trimming already removes pure insertions
/// and deletions, so a block is normally a true replacement. This is a preview
/// heuristic, not a patch format. A coarse (bulk) block is never paired, since no
/// correspondence between its lines was established.
fn assemble(raw: Vec<Raw>, old_lines: &[&str], new_lines: &[&str], pair_modified: bool) -> Vec<DiffLine> {
    let mut rows = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        if let Raw::Equal(old_index, new_index) = raw[index] {
            rows.push(DiffLine {
                kind: DiffLineKind::Equal,
                old_line: Some(old_index + 1),
                new_line: Some(new_index + 1),
                old_text: Some(old_lines[old_index].to_string()),
                new_text: None,
            });
            index += 1;
            continue;
        }

        let start = index;
        while index < raw.len() && !matches!(raw[index], Raw::Equal(..)) {
            index += 1;
        }
        let block = &raw[start..index];
        let removed: Vec<usize> = block
            .iter()
            .filter_map(|op| match op {
                Raw::Removed(i) => Some(*i),
                _ => None,
            })
            .collect();
        let added: Vec<usize> = block
            .iter()
            .filter_map(|op| match op {
                Raw::Added(j) => Some(*j),
                _ => None,
            })
            .collect();

        let paired = if pair_modified {
            removed.len().min(added.len())
        } else {
            0
        };
        for offset in 0..paired {
            let (old_index, new_index) = (removed[offset], added[offset]);
            rows.push(DiffLine {
                kind: DiffLineKind::Modified,
                old_line: Some(old_index + 1),
                new_line: Some(new_index + 1),
                old_text: Some(old_lines[old_index].to_string()),
                new_text: Some(new_lines[new_index].to_string()),
            });
        }
        for &old_index in &removed[paired..] {
            rows.push(DiffLine {
                kind: DiffLineKind::Removed,
                old_line: Some(old_index + 1),
                new_line: None,
                old_text: Some(old_lines[old_index].to_string()),
                new_text: None,
            });
        }
        for &new_index in &added[paired..] {
            rows.push(DiffLine {
                kind: DiffLineKind::Added,
                old_line: None,
                new_line: Some(new_index + 1),
                old_text: None,
                new_text: Some(new_lines[new_index].to_string()),
            });
        }
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(result: &DiffResult) -> Vec<DiffLineKind> {
        result.lines.iter().map(|line| line.kind).collect()
    }

    #[test]
    fn empty_files_are_identical() {
        let result = diff_text("", "");
        assert!(result.identical);
        assert!(!result.truncated);
        assert!(!result.coarse);
        assert!(result.lines.is_empty());
        assert_eq!(result.unchanged, 0);
        assert_eq!(
            (result.added, result.removed, result.modified),
            (0, 0, 0)
        );
    }

    #[test]
    fn compares_empty_files_against_content() {
        let added = diff_text("", "a\nb\n");
        assert!(!added.identical);
        assert_eq!(added.added, 2);
        assert_eq!(added.removed, 0);
        assert_eq!(kinds(&added), vec![DiffLineKind::Added, DiffLineKind::Added]);
        assert_eq!(added.lines[0].new_line, Some(1));
        assert_eq!(added.lines[0].new_text.as_deref(), Some("a"));
        assert_eq!(added.lines[1].new_line, Some(2));
        assert!(added.lines[0].old_line.is_none());

        let removed = diff_text("a\nb\n", "");
        assert_eq!(removed.removed, 2);
        assert_eq!(
            kinds(&removed),
            vec![DiffLineKind::Removed, DiffLineKind::Removed]
        );
        assert_eq!(removed.lines[1].old_line, Some(2));
        assert!(removed.lines[1].new_line.is_none());
    }

    #[test]
    fn pairs_changed_lines_as_modified() {
        let result = diff_text("a\nb\nc\n", "a\nB\nc\n");
        assert!(!result.identical);
        assert_eq!(result.modified, 1);
        assert_eq!(result.unchanged, 2);
        assert_eq!(
            kinds(&result),
            vec![
                DiffLineKind::Equal,
                DiffLineKind::Modified,
                DiffLineKind::Equal
            ]
        );
        let modified = &result.lines[1];
        assert_eq!(modified.old_text.as_deref(), Some("b"));
        assert_eq!(modified.new_text.as_deref(), Some("B"));
        assert_eq!(modified.old_line, Some(2));
        assert_eq!(modified.new_line, Some(2));
    }

    #[test]
    fn identifies_insertions_and_deletions_with_line_numbers() {
        let inserted = diff_text("a\nc\n", "a\nb\nc\n");
        assert_eq!(inserted.added, 1);
        assert_eq!(inserted.removed, 0);
        assert_eq!(inserted.modified, 0);
        assert_eq!(kinds(&inserted)[1], DiffLineKind::Added);
        assert_eq!(inserted.lines[1].new_line, Some(2));
        assert_eq!(inserted.lines[2].new_line, Some(3));
        assert_eq!(inserted.lines[2].old_line, Some(2));

        let deleted = diff_text("a\nb\nc\n", "a\nc\n");
        assert_eq!(deleted.removed, 1);
        assert_eq!(deleted.added, 0);
        assert_eq!(kinds(&deleted)[1], DiffLineKind::Removed);
        assert_eq!(deleted.lines[1].old_line, Some(2));
        assert_eq!(deleted.lines[2].old_line, Some(3));
    }

    #[test]
    fn ignores_line_ending_style_differences() {
        let result = diff_text("a = 1\r\nb = 2\r\n", "a = 1\nb = 2\n");
        assert!(
            result.identical,
            "CRLF vs LF must not count as a change: {result:?}"
        );
        assert!(!result.trailing_newline_changed);
    }

    #[test]
    fn reports_a_difference_limited_to_the_final_newline() {
        let result = diff_text("a\nb", "a\nb\n");
        assert!(!result.identical);
        assert!(result.trailing_newline_changed);
        assert!(result.lines.is_empty());
        assert_eq!(result.unchanged, 2);
        assert_eq!((result.added, result.removed, result.modified), (0, 0, 0));

        let reverse = diff_text("a\nb\n", "a\nb");
        assert!(reverse.trailing_newline_changed);
        assert!(!reverse.identical);
    }

    #[test]
    fn counts_blank_line_edits() {
        let result = diff_text("a\n\nb\n", "a\nb\n");
        assert_eq!(result.removed, 1);
        assert_eq!(result.unchanged, 2);
        assert_eq!(result.lines[1].kind, DiffLineKind::Removed);
        assert_eq!(result.lines[1].old_text.as_deref(), Some(""));
    }

    #[test]
    fn falls_back_to_a_coarse_block_for_a_large_middle() {
        // 3000 x 3000 cells exceeds the LCS bound, so no line-level pairing runs.
        let old: String = (0..3000).map(|i| format!("old-{i}\n")).collect();
        let new: String = (0..3000).map(|i| format!("new-{i}\n")).collect();

        let result = diff_text(&old, &new);

        assert!(result.coarse);
        assert!(!result.truncated);
        assert_eq!(result.removed, 3000);
        assert_eq!(result.added, 3000);
        assert_eq!(result.modified, 0);
        assert_eq!(result.lines.len(), 6000);
        assert_eq!(result.lines[0].kind, DiffLineKind::Removed);
        assert_eq!(result.lines[3000].kind, DiffLineKind::Added);
    }

    #[test]
    fn truncates_inputs_over_the_line_limit() {
        let old: String = (0..=MAX_DIFF_LINES).map(|i| format!("line-{i}\n")).collect();
        let new = old.replace("line-1\n", "line-1-changed\n");

        let result = diff_text(&old, &new);

        assert!(result.truncated);
        assert!(result.coarse);
        assert!(result.lines.is_empty());
        assert!(!result.identical);
        assert_eq!((result.added, result.removed, result.modified), (0, 0, 0));
    }

    #[test]
    fn diffs_a_large_file_without_hanging() {
        let mut old = String::new();
        let mut new = String::new();
        for i in 0..5000 {
            old.push_str(&format!("bind = SUPER, {i}, exec, app-{i}\n"));
            new.push_str(&format!("bind = SUPER+SHIFT, {i}, exec, app-{i}\n"));
        }
        let result = diff_text(&old, &new);
        // 5000 x 5000 exceeds the LCS bound, so the middle is one coarse block.
        assert!(!result.truncated);
        assert!(result.coarse);
        assert_eq!(result.removed, 5000);
        assert_eq!(result.added, 5000);
    }

    #[test]
    fn preview_labels_sides_and_exposes_the_diff() {
        let preview = DiffPreview::new(
            PathBuf::from("/home/user/hyprland.conf"),
            DiffSide::new("Saved file on disk", "old\n", Vec::new()),
            DiffSide::new(
                "Unsaved editor buffer",
                "new\n",
                vec!["warning".to_string()],
            ),
        );
        assert_eq!(preview.base_label, "Saved file on disk");
        assert_eq!(preview.compare_label, "Unsaved editor buffer");
        assert_eq!(preview.compare_warnings.len(), 1);
        assert_eq!(preview.result.modified, 1);
        assert_eq!(preview.result.lines[0].old_text.as_deref(), Some("old"));
        assert_eq!(preview.result.lines[0].new_text.as_deref(), Some("new"));
    }

    #[test]
    fn diff_lines_serialize_with_camel_case_fields() {
        let preview = DiffPreview::new(
            PathBuf::from("/tmp/a.conf"),
            DiffSide::new("base", "one\n", Vec::new()),
            DiffSide::new("compare", "two\n", Vec::new()),
        );
        let json = serde_json::to_value(&preview).expect("preview serializes");
        assert_eq!(json["baseLabel"], "base");
        assert_eq!(json["result"]["lines"][0]["kind"], "modified");
        assert_eq!(json["result"]["lines"][0]["oldLine"], 1);
        assert_eq!(json["result"]["lines"][0]["newText"], "two");
        assert_eq!(json["result"]["modified"], 1);
    }
}
