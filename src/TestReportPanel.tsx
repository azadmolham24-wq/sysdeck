export type DiagnosticSeverity = "error" | "warning" | "info";

export interface ValidationIssue {
  file: string;
  validatorId: string;
  validatorName: string;
  severity: DiagnosticSeverity;
  line: number | null;
  column: number | null;
  message: string;
}

export interface ValidatorSummary {
  id: string;
  name: string;
}

export interface TestedFile {
  path: string;
  validators: ValidatorSummary[];
}

export interface TestReport {
  testedAtUnixSecs: number;
  files: TestedFile[];
  issues: ValidationIssue[];
  errorCount: number;
  warningCount: number;
  infoCount: number;
  passed: boolean;
}

const SEVERITY_LABEL: Record<DiagnosticSeverity, string> = {
  error: "Error",
  warning: "Warning",
  info: "Note",
};

const SEVERITY_ORDER: Record<DiagnosticSeverity, number> = {
  error: 0,
  warning: 1,
  info: 2,
};

function baseName(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export function issueLocation(issue: ValidationIssue): string {
  const name = baseName(issue.file);
  if (issue.line === null) return name;
  return `${name}, line ${issue.line}`;
}

export function TestReportPanel({ report }: { report: TestReport }) {
  const shownIssues = [...report.issues].sort(
    (a, b) => SEVERITY_ORDER[a.severity] - SEVERITY_ORDER[b.severity],
  );

  const fileCount = report.files.length;
  const fileWord = fileCount === 1 ? "file" : "files";

  let summary: string;
  if (report.issues.length === 0) {
    summary = "No problems found. These checks cannot confirm the configuration works at runtime.";
  } else {
    const parts: string[] = [];
    if (report.errorCount > 0) parts.push(`${report.errorCount} error${report.errorCount === 1 ? "" : "s"}`);
    if (report.warningCount > 0) parts.push(`${report.warningCount} warning${report.warningCount === 1 ? "" : "s"}`);
    if (report.infoCount > 0) parts.push(`${report.infoCount} note${report.infoCount === 1 ? "" : "s"}`);
    summary = `Found ${parts.join(", ")} in ${fileCount} ${fileWord}.`;
  }

  return (
    <section className="test-report" aria-label="Configuration test results">
      <header className="test-report-head">
        <div className="test-report-title">
          <strong>Test results</strong>
          <span className={`test-status ${report.passed ? "pass" : "fail"}`}>
            {report.passed ? "No errors" : "Errors found"}
          </span>
        </div>
        <span className="test-report-meta">
          {fileCount} {fileWord} · {new Date(report.testedAtUnixSecs * 1000).toLocaleTimeString()}
        </span>
      </header>

      <p className="test-report-summary">{summary}</p>

      <ul className="test-file-list">
        {report.files.map((file) => (
          <li key={file.path}>
            <span className="test-file-name">{baseName(file.path)}</span>
            <span className="test-file-validators">
              {file.validators.length > 0
                ? `checked by ${file.validators.map((v) => v.name).join(", ")}`
                : "no validator matched this file"}
            </span>
          </li>
        ))}
      </ul>

      {shownIssues.length > 0 && (
        <ul className="test-issue-list">
          {shownIssues.map((issue, index) => (
            <li
              key={`${issue.file}:${issue.validatorId}:${issue.line ?? "none"}:${index}`}
              className={`test-issue sev-${issue.severity}`}
            >
              <span className="test-severity">{SEVERITY_LABEL[issue.severity]}</span>
              <span className="test-location" title={issue.file}>
                {issueLocation(issue)}
                {issue.column !== null ? `, column ${issue.column}` : ""}
              </span>
              <span className="test-message">{issue.message}</span>
              <span className="test-validator">{issue.validatorName}</span>
            </li>
          ))}
        </ul>
      )}

      <p className="test-disclaimer">
        These checks only read the open buffer. Passing them does not guarantee the
        configuration works at runtime, and nothing here was applied, reloaded, or
        switched.
      </p>
    </section>
  );
}
