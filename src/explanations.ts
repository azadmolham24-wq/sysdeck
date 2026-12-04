/**
 * Plain-language explanations for the parts of SysDeck a Linux beginner is
 * likely to find unfamiliar: what a config file is, what the sections mean,
 * how big a change is, and what an error is really saying.
 *
 * Rules this file follows:
 * - Plain language comes first, but the original technical text is always kept
 *   and returned alongside it, never replaced.
 * - Nothing is described as "safe" unless it genuinely has no effect outside
 *   the file being edited.
 * - Unknown error codes and messages fall back to the original text verbatim.
 */

export type ChangeScope = "file" | "desktop" | "system";

export interface ScopeInfo {
  /** Badge text: short enough for a toolbar. */
  short: string;
  label: string;
  /** What actually happens. */
  plain: string;
  /** How the user gets back to where they were. */
  undo: string;
}

export const CHANGE_SCOPES: Record<ChangeScope, ScopeInfo> = {
  file: {
    short: "File edit",
    label: "Ordinary file edit",
    plain:
      "Only the file on disk changes. Nothing is reloaded, applied, or activated, and nothing else on the computer is touched. The running system keeps using the old settings until something reads the file again.",
    undo:
      "Edit the file again, discard the changes in the editor, or restore an earlier backup from the Backups panel.",
  },
  desktop: {
    short: "Desktop change",
    label: "Desktop change",
    plain:
      "This changes how your desktop looks or behaves for the current user, but it does not change installed software, system services, or boot behaviour.",
    undo: "Undo the edit in the config file, or restore a backup of that file.",
  },
  system: {
    short: "System change",
    label: "System-level change",
    plain:
      "This changes the whole computer, not just a file: installed software, system services, and the entries offered at boot. It runs a system command as root and affects every user.",
    undo:
      "Switch back by activating a previous generation (rollback). Older generations stay listed so you can return to one.",
  },
};

export type ConceptId =
  | "config-file"
  | "nixos"
  | "hyprland"
  | "instance-signature"
  | "hyprland-config"
  | "hyprlang"
  | "lua-config"
  | "sourced-file"
  | "keybinding"
  | "modifier"
  | "dispatcher"
  | "monitor"
  | "animation"
  | "window-rule"
  | "reload"
  | "validator"
  | "diagnostic"
  | "generation"
  | "nixos-rebuild"
  | "flake"
  | "home-manager"
  | "sudo"
  | "backup-snapshot"
  | "restore";

export interface Concept {
  term: string;
  plain: string;
  /** A short, concrete example, when one helps. */
  example?: string;
}

export const CONCEPTS: Record<ConceptId, Concept> = {
  "config-file": {
    term: "Configuration file",
    plain:
      "A plain text file that tells a program how to behave. You edit it with a text editor; the program reads it when it starts or when it is asked to reload. Other files can be pulled in from one main file, so not everything lives in the file you opened.",
    example: "general {\n  gaps_in = 5\n}",
  },
  nixos: {
    term: "NixOS",
    plain:
      "A Linux distribution where the whole system (installed software, services, and boot entries) is described by configuration files. Changes are built and then activated as a new generation, rather than edited in place.",
  },
  hyprland: {
    term: "Hyprland",
    plain:
      "A tiling window manager for Wayland. It decides where windows appear, how you switch between them, and which keyboard shortcuts do what. It is not the whole desktop: the bar, launcher, and lock screen are usually separate programs.",
  },
  "instance-signature": {
    term: "Instance signature",
    plain:
      "A per-session identifier that Hyprland exposes in an environment variable. Programs use it to find the running session. A value can remain after the session has stopped, which is why SysDeck asks Hyprland directly whether it is actually running.",
  },
  "hyprland-config": {
    term: "Hyprland configuration",
    plain:
      "Hyprland reads one main config file plus any files that file includes, then keeps those settings in memory until it reloads or restarts.",
  },
  hyprlang: {
    term: "hyprlang (`.conf`) format",
    plain:
      "Hyprland's classic text format. Settings look like `name = value`, and groups of settings live inside `category { ... }` blocks. Text after `#` is a comment and is ignored.",
    example: "$mainMod = SUPER\nbind = $mainMod, Q, killactive",
  },
  "lua-config": {
    term: "Lua (`.lua`) format",
    plain:
      "Newer Hyprland versions can read the config as a Lua script. Settings are function calls such as `hl.config({...})` and `hl.bind(...)`, so the file is code rather than plain `key = value` lines.",
    example: "hl.bind(\"SUPER + Q\", hl.dsp.window.close())",
  },
  "sourced-file": {
    term: "Included (sourced) file",
    plain:
      "A second config file that the main file pulls in. Changing the included file changes Hyprland just as much as changing the main file, which is why SysDeck lists every file in the chain.",
  },
  keybinding: {
    term: "Keybinding",
    plain:
      "A shortcut that runs a command when you press a key combination. It usually has three parts: the modifiers held down, the key, and what should happen.",
    example: "bind = SUPER, Q, killactive",
  },
  modifier: {
    term: "Modifier",
    plain:
      "A key you hold while pressing another key: SUPER (the Windows/Command key on most keyboards), SHIFT, CTRL, or ALT.",
  },
  dispatcher: {
    term: "Dispatcher",
    plain:
      "The part of a keybinding that says what to do, such as closing the focused window or switching workspace.",
    example: "killactive",
  },
  monitor: {
    term: "Monitor rule",
    plain:
      "Describes a screen: its name, resolution, refresh rate, position, and scale. A rule that names the wrong screen is silently ignored, so a monitor that stays dark is often a name or connector mistake rather than a broken config.",
    example: "monitor = DP-1, 2560x1440@144, 0x0, 1",
  },
  animation: {
    term: "Animation setting",
    plain:
      "Controls how windows and workspaces move on screen: which animations are enabled, and their speed and curves.",
    example: "animation = windows, 1, 7, myBezier",
  },
  "window-rule": {
    term: "Window rule",
    plain:
      "Tells Hyprland to treat certain windows differently: float them, move them to another workspace, or change their opacity, based on the window's class or title.",
    example: "windowrule = float, ^(pavucontrol)$",
  },
  reload: {
    term: "Reload",
    plain:
      "Asks the running Hyprland session to read its config files again. Until a reload happens, edits on disk have no visible effect. SysDeck deliberately never reloads for you, so you stay in control of when your desktop changes.",
  },
  validator: {
    term: "Validator (Test Configuration)",
    plain:
      "A read-only checker that looks at the text of a file and reports likely mistakes, such as an unclosed bracket or a keybinding with too few parts. It does not prove the configuration works, and it never applies anything.",
  },
  diagnostic: {
    term: "Test result",
    plain:
      "One finding from a validator: an error (likely broken), a warning (possibly wrong), or a note (informational). Each result keeps the exact original message for reference.",
  },
  generation: {
    term: "Generation",
    plain:
      "A saved snapshot of a complete NixOS system configuration. Activating a configuration creates a new generation, and every older generation stays available, so you can return to one if a change goes wrong.",
  },
  "nixos-rebuild": {
    term: "nixos-rebuild",
    plain:
      "The NixOS command that builds a configuration and makes it the active system. It runs as root because it replaces system files and the boot menu.",
  },
  flake: {
    term: "Flake",
    plain:
      "A Nix configuration layout built around a `flake.nix` file, which pins exactly which package versions the system uses.",
  },
  "home-manager": {
    term: "Home Manager",
    plain:
      "A separate tool that manages config files for one user. Its settings are not installed by `nixos-rebuild`, which is why SysDeck does not offer it as a system switch target.",
  },
  sudo: {
    term: "sudo (elevation)",
    plain:
      "sudo runs a command with administrator rights. SysDeck uses `sudo -n`, which never asks for a password inside the app: if your credentials are not already cached, the command fails and you see the real error. Authenticate yourself with `sudo -v` in a terminal first.",
  },
  "backup-snapshot": {
    term: "Backup snapshot",
    plain:
      "A verified copy of a file's exact contents, taken automatically before SysDeck overwrites an existing file. It records the size, a checksum, and the file permissions.",
  },
  restore: {
    term: "Restore",
    plain:
      "Puts a snapshot's contents back on disk. The current file is copied to a fresh safety backup first, so restoring is itself reversible.",
  },
};

/** Which concept explains each recognized Hyprland section card. */
export const SECTION_CONCEPTS: Record<
  "keybindings" | "monitors" | "animations" | "windowRules",
  ConceptId
> = {
  keybindings: "keybinding",
  monitors: "monitor",
  animations: "animation",
  windowRules: "window-rule",
};

export interface PlainError {
  title: string;
  /** One or two sentences a beginner can act on. */
  plain: string;
  /** What to try next. */
  nextStep: string;
  /** The original message, unchanged. */
  technical: string;
}

interface ErrorExplainer {
  title: string;
  plain: string;
  nextStep: string;
}

const ERROR_EXPLAINERS: Record<string, ErrorExplainer> = {
  INVALID_INPUT: {
    title: "That input was not accepted",
    plain:
      "Something in the request was empty or in a form SysDeck does not accept, so nothing was changed.",
    nextStep: "Check the value and try again; the original message below names the part that was rejected.",
  },
  NOT_FOUND: {
    title: "That file or folder does not exist",
    plain:
      "The path SysDeck tried to use is not there. It may have been renamed, moved, or deleted, so nothing was changed.",
    nextStep:
      "Use the Explorer to find the current location, then open or save again.",
  },
  PERMISSION_DENIED: {
    title: "Your user is not allowed to change this file",
    plain:
      "The file belongs to another user or to the system. SysDeck will not silently take administrator rights, so the write did not happen and your edits are still in the editor.",
    nextStep:
      "Save somewhere your user owns, or change the file yourself with a command you choose and can see. SysDeck does not elevate on its own.",
  },
  UNSUPPORTED: {
    title: "SysDeck does not support that operation",
    plain: "This action is not one SysDeck implements, so nothing was attempted.",
    nextStep: "Use the feature the message names, or do this step manually.",
  },
  BACKUP_FAILED: {
    title: "The backup could not be created",
    plain:
      "SysDeck refused to continue without a verified copy of the current file, so the original file was left untouched.",
    nextStep:
      "Check free disk space and the backup folder shown in the Backups panel, then try again.",
  },
  IO_ERROR: {
    title: "The disk operation did not finish",
    plain:
      "The operating system returned an input/output error while reading or writing. This is usually a full disk, a disconnected drive, or a permissions problem, not a mistake in your text.",
    nextStep: "Check free space and that the location is writable, then retry.",
  },
  INTEGRATION_ERROR: {
    title: "SysDeck could not talk to the system tool",
    plain:
      "The program behind this feature (such as Hyprland's `hyprctl` or NixOS tooling) could not be reached or failed, so SysDeck has no result to show.",
    nextStep:
      "Make sure the tool is installed and the session is running, then refresh. The original message below is the tool's own output.",
  },
};

/** Every error code this module knows how to explain. */
export const ERROR_CODES = Object.keys(ERROR_EXPLAINERS);

/**
 * Turns an IPC error into plain language while keeping the original message.
 *
 * An unknown or missing code is not guessed at: the original message becomes
 * both the plain text and the technical detail.
 */
export function explainError(code: string | null, message: string): PlainError {
  const explainer = code ? ERROR_EXPLAINERS[code] : undefined;
  if (!explainer) {
    return {
      title: "Something went wrong",
      plain: message,
      nextStep:
        "Nothing else was changed. The message below is the original text SysDeck received.",
      technical: message,
    };
  }
  return { ...explainer, technical: message };
}

export interface PlainDiagnostic {
  /** Beginner-friendly restatement of what is wrong. */
  plain: string;
  /** The validator's original message, unchanged. */
  technical: string;
}

const DIAGNOSTIC_EXPLAINERS: { pattern: RegExp; plain: (m: RegExpMatchArray) => string }[] = [
  {
    pattern: /expected `key = value` or `category \{\}`, found neither/,
    plain: () =>
      "This line is not a setting and not the start of a section. A setting looks like `gaps_in = 5`; a section starts with a name such as `general {`.",
  },
  {
    pattern: /missing setting name before `=`/,
    plain: () =>
      "This line has an `=` sign but nothing before it, so there is no setting name to assign a value to.",
  },
  {
    pattern: /^`(.+)` has no value after `=`$/,
    plain: (m) =>
      `The setting \`${m[1]}\` has nothing after the \`=\`. Give it a value, or remove the line if the setting is not needed.`,
  },
  {
    pattern: /^`(bind[^`]*)` needs at least a modifier, a key, and a dispatcher/,
    plain: () =>
      "A keybinding needs at least three comma-separated parts: the modifier (for example `SUPER`), the key, and the action to run.",
  },
  {
    pattern: /^block `(.+)` opened here is never closed$/,
    plain: (m) =>
      `The section \`${m[1]}\` starts with \`{\` but never gets a matching \`}\`. Add the closing brace, usually after the last setting in that section.`,
  },
  {
    pattern: /^`(.+)` opened here is never closed$/,
    plain: (m) =>
      `This \`${m[1]}\` is opened but never closed. Add the matching closing bracket at the end of the text it wraps.`,
  },
  {
    pattern: /^unterminated string starting on line (\d+)$/,
    plain: (m) =>
      `A quoted text value starts on line ${m[1]} and never ends before the line break. Close the quote with the same quote character you opened it with.`,
  },
  {
    pattern: /^unexpected closing `(.+)` with no matching opener$/,
    plain: (m) =>
      `There is an extra closing \`${m[1]}\` with no matching opening bracket before it. Remove it, or add the opening bracket it belongs to.`,
  },
  {
    pattern: /^closing `(.+)` does not match `(.+)` opened on line (\d+)$/,
    plain: (m) =>
      `This closing \`${m[1]}\` does not match the \`${m[2]}\` opened on line ${m[3]}. Brackets must close in the reverse order they were opened.`,
  },
  {
    pattern: /^This file is empty/,
    plain: () => "The file has no content, so there was nothing to check.",
  },
  {
    pattern: /^No registered validator knows this file type/,
    plain: () =>
      "SysDeck has no checker for this kind of file, so it was not checked. That is not a pass: it means the file was skipped.",
  },
  {
    pattern: /^The check could not run: /,
    plain: () =>
      "The checker itself could not run, so this file was not checked. This is a limitation of SysDeck or a missing tool, not proof that the file is correct.",
  },
];

/**
 * Explains one validator message in plain language.
 *
 * Unrecognized messages are returned unchanged as the plain text, so a
 * beginner still sees exactly what the checker said.
 */
export function explainDiagnostic(message: string): PlainDiagnostic {
  const trimmed = message.trim();
  for (const { pattern, plain } of DIAGNOSTIC_EXPLAINERS) {
    const match = trimmed.match(pattern);
    if (match) {
      return { plain: plain(match), technical: message };
    }
  }
  return { plain: message, technical: message };
}

export type SystemOperationKind = "switch" | "rollback";

export interface OperationExplanation {
  title: string;
  scope: ChangeScope;
  /** What will happen in plain language. */
  plain: string;
  /** How to undo it. */
  undo: string;
}

export function explainOperation(kind: SystemOperationKind): OperationExplanation {
  if (kind === "rollback") {
    return {
      title: "Roll back to the previous generation",
      scope: "system",
      plain:
        "Makes the system that was active before the current one the active system again, and adds it as a new boot entry. This affects every user and the software that is installed, not just a config file.",
      undo: CHANGE_SCOPES.system.undo,
    };
  }
  return {
    title: "Switch to this configuration",
    scope: "system",
    plain:
      "Builds the selected NixOS configuration and makes it the active system. This affects every user and the software that is installed, not just a config file.",
    undo: CHANGE_SCOPES.system.undo,
  };
}
