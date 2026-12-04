import type { ReactNode } from "react";
import {
  CHANGE_SCOPES,
  CONCEPTS,
  explainError,
  type ChangeScope,
  type ConceptId,
} from "./explanations";

/**
 * A short badge that says how far a change reaches: one file, the desktop, or
 * the whole system. Used wherever an action could be mistaken for a harmless
 * file edit.
 */
export function ScopeBadge({ scope }: { scope: ChangeScope }) {
  const info = CHANGE_SCOPES[scope];
  return (
    <span
      className={`scope-badge scope-${scope}`}
      title={`${info.label}: ${info.plain}`}
    >
      {info.short}
    </span>
  );
}

/**
 * Inline "what does this mean?" help for an unfamiliar concept.
 *
 * Collapsed by default so it does not crowd the panel, but always one click
 * away and never removes any information.
 */
export function ConceptHelp({
  concept,
  label = "What's this?",
}: {
  concept: ConceptId;
  label?: string;
}) {
  const info = CONCEPTS[concept];
  return (
    <details className="concept-help">
      <summary title={`Explain: ${info.term}`}>{label}</summary>
      <div className="concept-help-body">
        <strong>{info.term}</strong>
        <p>{info.plain}</p>
        {info.example && <pre>{info.example}</pre>}
      </div>
    </details>
  );
}

/** Collapsible container for technical detail that stays available on demand. */
export function AdvancedDetails({
  summary,
  children,
}: {
  summary: string;
  children: ReactNode;
}) {
  return (
    <details className="advanced-details">
      <summary>{summary}</summary>
      <div className="advanced-details-body">{children}</div>
    </details>
  );
}

/**
 * Error banner that leads with plain language, then offers the verbatim
 * technical message. The original message is never altered or dropped.
 */
export function ErrorNotice({
  code,
  message,
  context,
  onDismiss,
}: {
  code: string | null;
  message: string;
  /** Extra plain-language context, e.g. "your edits are still in the tab". */
  context?: string;
  onDismiss: () => void;
}) {
  const explained = explainError(code, message);
  return (
    <div className="error-bar plain-error" role="alert">
      <div className="plain-error-body">
        <strong className="plain-error-title">{explained.title}</strong>
        <span className="plain-error-text">
          {explained.plain}
          {context ? ` ${context}` : ""}
        </span>
        <span className="plain-error-next">{explained.nextStep}</span>
        <AdvancedDetails summary="Technical details">
          <code className="plain-error-tech">{explained.technical}</code>
        </AdvancedDetails>
      </div>
      <button
        type="button"
        className="notice-dismiss"
        onClick={onDismiss}
        aria-label="Dismiss error"
      >
        ×
      </button>
    </div>
  );
}

/**
 * Visible warning block for dangerous operations. Unlike technical detail,
 * these are not collapsed: the warning itself must be read before confirming.
 */
export function DangerNotice({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  return (
    <div className="danger-notice" role="note">
      <strong className="danger-notice-title">{title}</strong>
      <div className="danger-notice-body">{children}</div>
    </div>
  );
}
