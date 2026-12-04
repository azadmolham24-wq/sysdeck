import { test } from "node:test";
import assert from "node:assert/strict";
import {
  CHANGE_SCOPES,
  CONCEPTS,
  ERROR_CODES,
  explainDiagnostic,
  explainError,
  explainOperation,
} from "../src/explanations.ts";

test("known error codes get plain language but keep the exact technical text", () => {
  const message = "open /etc/nixos/configuration.nix: permission denied (os error 13)";
  const explained = explainError("PERMISSION_DENIED", message);

  assert.match(explained.title, /not allowed/i);
  assert.match(explained.plain, /did not happen/i);
  assert.doesNotMatch(explained.plain, /os error 13/);
  assert.equal(explained.technical, message);
  assert.ok(explained.nextStep.length > 0);
});

test("every advertised error code has a distinct plain explanation", () => {
  assert.ok(ERROR_CODES.length >= 7);
  for (const code of ERROR_CODES) {
    const explained = explainError(code, `${code} raw text`);
    assert.notEqual(explained.title, "Something went wrong", code);
    assert.equal(explained.technical, `${code} raw text`, code);
    assert.ok(explained.plain.length > 0, code);
    assert.ok(explained.nextStep.length > 0, code);
  }
});

test("unknown or missing error codes are never guessed at", () => {
  const message = "weird failure: something new";
  for (const code of [null, "SOMETHING_NEW"]) {
    const explained = explainError(code, message);
    assert.equal(explained.plain, message);
    assert.equal(explained.technical, message);
  }
});

test("the three change scopes are distinct and never overstate safety", () => {
  assert.equal(CHANGE_SCOPES.file.short, "File edit");
  assert.equal(CHANGE_SCOPES.system.short, "System change");
  assert.match(CHANGE_SCOPES.file.plain, /nothing is reloaded, applied/i);
  assert.match(CHANGE_SCOPES.system.plain, /every user/i);
  assert.notEqual(CHANGE_SCOPES.file.plain, CHANGE_SCOPES.system.plain);
  for (const scope of Object.values(CHANGE_SCOPES)) {
    assert.ok(scope.undo.length > 0);
    assert.doesNotMatch(scope.plain, /\bis safe\b/i);
  }
});

test("system operations are always described as system-level changes", () => {
  for (const kind of ["switch", "rollback"] as const) {
    const operation = explainOperation(kind);
    assert.equal(operation.scope, "system");
    assert.match(operation.plain, /every user/i);
    assert.ok(operation.undo.length > 0);
  }
  assert.notEqual(explainOperation("switch").plain, explainOperation("rollback").plain);
});

test("known diagnostics are restated in plain language, original retained", () => {
  const cases = [
    "`bind = SUPER, Q` needs at least a modifier, a key, and a dispatcher",
    "block `general` opened here is never closed",
    "unterminated string starting on line 4",
    "This file is empty",
    "No registered validator knows this file type",
  ];

  for (const message of cases) {
    const explained = explainDiagnostic(message);
    assert.equal(explained.technical, message);
    assert.notEqual(explained.plain, message, message);
  }
});

test("unrecognized diagnostics are shown verbatim rather than silently dropped", () => {
  const message = "brand new checker output";
  const explained = explainDiagnostic(message);
  assert.equal(explained.plain, message);
  assert.equal(explained.technical, message);
});

test("diagnostic restatements ignore surrounding whitespace for matching", () => {
  const message = "This file is empty";
  const padded = explainDiagnostic(`  ${message}  `);
  assert.equal(padded.plain, explainDiagnostic(message).plain);
  assert.equal(padded.technical, `  ${message}  `);
});

test("every concept has a term and plain description", () => {
  for (const [id, concept] of Object.entries(CONCEPTS)) {
    assert.ok(concept.term.length > 0, id);
    assert.ok(concept.plain.length > 0, id);
  }
});
