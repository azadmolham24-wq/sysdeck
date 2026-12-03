import { useEffect, useMemo, useState } from "react";

export type DiffLineKind = "equal" | "added" | "removed" | "modified";

export interface DiffLine {
  kind: DiffLineKind;
  oldLine: number | null;
  newLine: number | null;
  oldText: string | null;
  newText: string | null;
}

export interface DiffResult {
  lines: DiffLine[];
  added: number;
  removed: number;
  modified: number;
  unchanged: number;
  identical: boolean;
  trailingNewlineChanged: boolean;
  coarse: boolean;
  truncated: boolean;
}

export interface DiffPreview {
  path: string;
  baseLabel: string;
  compareLabel: string;
  baseWarnings: string[];
  compareWarnings: string[];
  result: DiffResult;
}

interface DiffViewProps {
  preview: DiffPreview;
}

type Row =
  | { type: "line"; line: DiffLine; index: number }
  | { type: "gap"; count: number; groupStart: number };

/** Number of unchanged lines kept above and below a collapsed gap. */
const CONTEXT_LINES = 2;
/** Unchanged runs longer than this are collapsed by default. */
const COLLAPSE_THRESHOLD = 8;

function buildRows(lines: DiffLine[], expanded: Set<number>): Row[] {
  const rows: Row[] = [];
  let i = 0;
  while (i < lines.length) {
    if (lines[i].kind !== "equal") {
      rows.push({ type: "line", line: lines[i], index: i });
      i += 1;
      continue;
    }

    let end = i;
    while (end < lines.length && lines[end].kind === "equal") end += 1;
    const count = end - i;

    if (count > COLLAPSE_THRESHOLD && !expanded.has(i)) {
      for (let k = 0; k < CONTEXT_LINES; k += 1) {
        rows.push({ type: "line", line: lines[i + k], index: i + k });
      }
      rows.push({
        type: "gap",
        count: count - CONTEXT_LINES * 2,
        groupStart: i,
      });
      for (let k = count - CONTEXT_LINES; k < count; k += 1) {
        rows.push({ type: "line", line: lines[i + k], index: i + k });
      }
    } else {
      for (let k = i; k < end; k += 1) {
        rows.push({ type: "line", line: lines[k], index: k });
      }
    }
    i = end;
  }
  return rows;
}

/**
 * Read-only side-by-side line diff. There is no button here that writes,
 * applies, or reverts anything.
 */
export function DiffView({ preview }: DiffViewProps) {
  const { result } = preview;
  const [expanded, setExpanded] = useState<Set<number>>(new Set());

  useEffect(() => {
    setExpanded(new Set());
  }, [preview]);

  const rows = useMemo(
    () => buildRows(result.lines, expanded),
    [result.lines, expanded],
  );

  const toggleGap = (groupStart: number) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(groupStart)) next.delete(groupStart);
      else next.add(groupStart);
      return next;
    });
  };

  const warnings = [...preview.baseWarnings, ...preview.compareWarnings];

  return (
    <div className="diff-view">
      <div className="diff-meta">
        <span className="diff-side-label" title={preview.path}>
          {preview.baseLabel}
        </span>
        <span className="diff-arrow">→</span>
        <span className="diff-side-label">{preview.compareLabel}</span>
        <span className="diff-stats">
          {result.identical ? (
            <span className="diff-chip">no changes</span>
          ) : (
            <>
              <span className="diff-chip added">+{result.added}</span>
              <span className="diff-chip removed">−{result.removed}</span>
              <span className="diff-chip modified">~{result.modified}</span>
            </>
          )}
        </span>
      </div>

      {warnings.length > 0 && (
        <div className="diff-warning">{warnings.join(" ")}</div>
      )}

      {result.truncated ? (
        <div className="diff-note">
          These files are too large for a line-by-line preview (limit 20,000
          lines per side). No lines were compared.
        </div>
      ) : result.identical ? (
        <div className="diff-note">
          No differences: the compared content matches the base exactly.
        </div>
      ) : result.trailingNewlineChanged ? (
        <div className="diff-note">
          The only difference is the final newline. The visible line text is
          identical.
        </div>
      ) : (
        <>
          {result.coarse && (
            <div className="diff-note">
              Large change: this block is too large for a line-level diff, so
              every base line is shown as removed and every compared line as
              added.
            </div>
          )}
          <div className="diff-scroll">
            <table className="diff-table">
              <tbody>
                {rows.map((row) =>
                  row.type === "gap" ? (
                    <tr key={`gap-${row.groupStart}`} className="diff-gap-row">
                      <td colSpan={4}>
                        <button
                          type="button"
                          className="diff-gap-btn"
                          onClick={() => toggleGap(row.groupStart)}
                        >
                          Show {row.count} unchanged line
                          {row.count === 1 ? "" : "s"}
                        </button>
                      </td>
                    </tr>
                  ) : (
                    <tr
                      key={`line-${row.index}`}
                      className={`diff-row diff-${row.line.kind}`}
                    >
                      <td className="diff-num">{row.line.oldLine ?? ""}</td>
                      <td className="diff-cell diff-old">
                        {row.line.oldText ?? ""}
                      </td>
                      <td className="diff-num">{row.line.newLine ?? ""}</td>
                      <td className="diff-cell diff-new">
                        {row.line.newText ?? row.line.oldText ?? ""}
                      </td>
                    </tr>
                  ),
                )}
              </tbody>
            </table>
          </div>
        </>
      )}
    </div>
  );
}
