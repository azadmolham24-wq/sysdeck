export type LanguageId =
  | "nix"
  | "hyprland"
  | "shell"
  | "json"
  | "toml"
  | "yaml"
  | "rust"
  | "typescript"
  | "markdown"
  | "plaintext";

export function detectLanguage(fileName: string): LanguageId {
  const lower = fileName.toLowerCase();
  if (lower.endsWith(".nix")) return "nix";
  if (
    lower.startsWith("hypr") ||
    lower.endsWith(".conf") ||
    lower.endsWith(".hl") ||
    lower.endsWith(".ini") ||
    lower.endsWith(".cfg")
  ) {
    return "hyprland";
  }
  if (
    lower.endsWith(".sh") ||
    lower.endsWith(".bash") ||
    lower.endsWith(".zsh") ||
    lower === ".env" ||
    lower.endsWith(".env")
  ) {
    return "shell";
  }
  if (lower.endsWith(".json") || lower.endsWith(".jsonc") || lower === "flake.lock") {
    return "json";
  }
  if (lower.endsWith(".toml")) return "toml";
  if (lower.endsWith(".yml") || lower.endsWith(".yaml")) return "yaml";
  if (lower.endsWith(".rs")) return "rust";
  if (
    lower.endsWith(".ts") ||
    lower.endsWith(".tsx") ||
    lower.endsWith(".js") ||
    lower.endsWith(".jsx")
  ) {
    return "typescript";
  }
  if (lower.endsWith(".md")) return "markdown";
  return "plaintext";
}

export function languageLabel(lang: LanguageId): string {
  switch (lang) {
    case "nix":
      return "Nix";
    case "hyprland":
      return "Hyprland / Conf";
    case "shell":
      return "Shell";
    case "json":
      return "JSON";
    case "toml":
      return "TOML";
    case "yaml":
      return "YAML";
    case "rust":
      return "Rust";
    case "typescript":
      return "TS / JS";
    case "markdown":
      return "Markdown";
    default:
      return "Plain Text";
  }
}

export function escapeHtml(text: string): string {
  return text
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}

const LANGUAGE_PATTERNS: Record<LanguageId, RegExp | null> = {
  nix: /(#[^\n]*|\/\*[\s\S]*?\*\/|''[\s\S]*?''|"(?:\\.|[^"\\])*"|\b(?:let|in|with|inherit|rec|if|then|else|assert|import|or|true|false|null)\b|\b\d+(?:\.\d+)?\b|[a-zA-Z_][\w-]*(?=\s*=))/g,
  hyprland: /(#[^\n]*|"(?:\\.|[^"\\])*"|^\s*[\w.-]+\s*(?=\{)|[a-zA-Z_][\w.-]*(?=\s*=)|\b(?:true|false|yes|no|on|off|rgba?|SUPER|SHIFT|CTRL|ALT|MOD\d?)\b|\b\d+(?:\.\d+)?\b)/gm,
  shell: /(#[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\$\{?[\w@*#?]+\}?|\b(?:if|then|elif|else|fi|for|in|do|done|while|case|esac|function|export|local|return|exit)\b|\b\d+\b)/g,
  json: /("(?:\\.|[^"\\])*"(?=\s*:)|"(?:\\.|[^"\\])*"|\b(?:true|false|null)\b|-?\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?\b)/g,
  toml: /(#[^\n]*|^\s*\[[^\]]+\]|"(?:\\.|[^"\\])*"|'(?:[^']*)'|[a-zA-Z_][\w.-]*(?=\s*=)|\b(?:true|false)\b|\b\d+(?:\.\d+)?\b)/gm,
  yaml: /(#[^\n]*|"(?:\\.|[^"\\])*"|'(?:''|[^'])*'|[a-zA-Z_][\w.-]*(?=\s*:)|\b(?:true|false|null|yes|no)\b|\b\d+(?:\.\d+)?\b)/g,
  rust: /(\/\/[^\n]*|\/\*[\s\S]*?\*\/|"(?:\\.|[^"\\])*"|\b(?:fn|let|mut|pub|struct|enum|impl|trait|match|if|else|for|while|loop|return|use|mod|crate|self|super|where|async|await|const|static|type|true|false|Some|None|Ok|Err)\b|\b\d+(?:_\d+)*(?:\.\d+)?\b)/g,
  typescript: /(\/\/[^\n]*|\/\*[\s\S]*?\*\/|`(?:\\.|[^`\\])*`|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\b(?:import|export|from|const|let|var|function|return|if|else|for|while|switch|case|break|type|interface|extends|implements|async|await|try|catch|throw|new|true|false|null|undefined)\b|\b\d+(?:\.\d+)?\b)/g,
  markdown: /^(#{1,6}\s[^\n]*|>[^\n]*|```[\s\S]*?```|`[^`\n]+`|\*\*[^*\n]+\*\*)/gm,
  plaintext: null,
};

function classifyToken(token: string, lang: LanguageId): string {
  if (
    token.startsWith("#") &&
    lang !== "markdown"
  ) {
    return "tok-comment";
  }
  if (token.startsWith("//") || token.startsWith("/*")) {
    return "tok-comment";
  }
  if (
    token.startsWith('"') ||
    token.startsWith("'") ||
    token.startsWith("`")
  ) {
    return "tok-string";
  }
  if (token.startsWith("$") || token.startsWith("[") || token.startsWith(">")) {
    return "tok-key";
  }
  if (/^-?\d/.test(token)) {
    return "tok-number";
  }
  if (lang === "markdown" && token.startsWith("#")) {
    return "tok-keyword";
  }
  if (
    /^(?:let|in|with|inherit|rec|if|then|else|assert|import|or|fn|mut|pub|struct|enum|impl|trait|match|for|while|loop|return|use|mod|crate|self|super|where|async|await|const|static|type|var|function|switch|case|break|interface|extends|implements|try|catch|throw|new|from|export|elif|fi|do|done|esac|local|exit|true|false|null|undefined|yes|no|on|off|Some|None|Ok|Err|SUPER|SHIFT|CTRL|ALT)$/.test(
      token,
    )
  ) {
    return "tok-keyword";
  }
  return "tok-key";
}

function highlightSegment(segment: string, lang: LanguageId): string {
  if (!segment) return "";
  const pattern = LANGUAGE_PATTERNS[lang];
  if (!pattern || segment.length > 200_000) {
    return escapeHtml(segment);
  }
  pattern.lastIndex = 0;
  let result = "";
  let lastIndex = 0;
  let match: RegExpExecArray | null;
  while ((match = pattern.exec(segment)) !== null) {
    if (match.index > lastIndex) {
      result += escapeHtml(segment.slice(lastIndex, match.index));
    }
    const token = match[0];
    const cls = classifyToken(token, lang);
    result += `<span class="${cls}">${escapeHtml(token)}</span>`;
    lastIndex = pattern.lastIndex;
    if (match[0].length === 0) {
      pattern.lastIndex += 1;
    }
  }
  if (lastIndex < segment.length) {
    result += escapeHtml(segment.slice(lastIndex));
  }
  return result;
}

export function findMatchIndices(
  text: string,
  query: string,
  caseSensitive: boolean,
): number[] {
  if (!query) return [];
  const haystack = caseSensitive ? text : text.toLowerCase();
  const needle = caseSensitive ? query : query.toLowerCase();
  const indices: number[] = [];
  let idx = 0;
  while (idx <= haystack.length - needle.length) {
    const found = haystack.indexOf(needle, idx);
    if (found === -1) break;
    indices.push(found);
    idx = found + Math.max(1, needle.length);
  }
  return indices;
}

export function highlightCodeToHtml(
  text: string,
  lang: LanguageId,
  searchQuery: string,
  caseSensitive: boolean,
  activeMatchIndex: number,
): string {
  const matches = findMatchIndices(text, searchQuery, caseSensitive);
  if (matches.length === 0) {
    const html = highlightSegment(text, lang);
    return text.endsWith("\n") ? `${html} ` : html;
  }

  let out = "";
  let cursor = 0;
  matches.forEach((start, idx) => {
    if (start > cursor) {
      out += highlightSegment(text.slice(cursor, start), lang);
    }
    const end = start + searchQuery.length;
    const cls = idx === activeMatchIndex ? "search-hit active" : "search-hit";
    out += `<mark class="${cls}">${escapeHtml(text.slice(start, end))}</mark>`;
    cursor = end;
  });
  if (cursor < text.length) {
    out += highlightSegment(text.slice(cursor), lang);
  }
  return text.endsWith("\n") ? `${out} ` : out;
}
