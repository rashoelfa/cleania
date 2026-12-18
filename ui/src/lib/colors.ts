import { tokens } from "@fluentui/react-components";

const CATEGORY_TOKENS = {
  video: tokens.colorPaletteBlueBorderActive,
  image: tokens.colorPaletteGreenBorderActive,
  audio: tokens.colorPaletteMarigoldBorderActive,
  archive: tokens.colorPaletteDarkOrangeBorderActive,
  exec: tokens.colorPaletteCranberryBorderActive,
  doc: tokens.colorPalettePurpleBorderActive,
  code: tokens.colorPaletteTealBorderActive,
  disk: tokens.colorPaletteBerryBorderActive,
  cache: tokens.colorPalettePlatinumBorderActive,
  other: tokens.colorPaletteSteelBorderActive,
} as const;

type Category = keyof typeof CATEGORY_TOKENS;

const FALLBACK_PALETTE_TOKENS = [
  tokens.colorPaletteRoyalBlueBorderActive,
  tokens.colorPaletteForestBorderActive,
  tokens.colorPalettePumpkinBorderActive,
  tokens.colorPaletteMagentaBorderActive,
  tokens.colorPaletteLavenderBorderActive,
  tokens.colorPaletteSeafoamBorderActive,
  tokens.colorPaletteGrapeBorderActive,
  tokens.colorPaletteCornflowerBorderActive,
  tokens.colorPaletteGoldBorderActive,
  tokens.colorPaletteLightTealBorderActive,
  tokens.colorPalettePlumBorderActive,
  tokens.colorPaletteNavyBorderActive,
] as const;

const EXT_CATEGORY: Record<string, Category> = {
  // Video
  mp4: "video",
  mkv: "video",
  mov: "video",
  avi: "video",
  webm: "video",
  wmv: "video",
  m4v: "video",
  // Image
  jpg: "image",
  jpeg: "image",
  png: "image",
  webp: "image",
  gif: "image",
  bmp: "image",
  svg: "image",
  psd: "image",
  raw: "image",
  heic: "image",
  ico: "image",
  // Audio
  mp3: "audio",
  flac: "audio",
  wav: "audio",
  aac: "audio",
  ogg: "audio",
  m4a: "audio",
  // Archive
  zip: "archive",
  "7z": "archive",
  rar: "archive",
  tar: "archive",
  gz: "archive",
  xz: "archive",
  zst: "archive",
  cab: "archive",
  // Executable / binary
  exe: "exec",
  dll: "exec",
  sys: "exec",
  msi: "exec",
  so: "exec",
  pdb: "exec",
  lib: "exec",
  // Documents
  pdf: "doc",
  doc: "doc",
  docx: "doc",
  xls: "doc",
  xlsx: "doc",
  ppt: "doc",
  pptx: "doc",
  txt: "doc",
  md: "doc",
  csv: "doc",
  // Code
  ts: "code",
  tsx: "code",
  js: "code",
  jsx: "code",
  rs: "code",
  py: "code",
  go: "code",
  c: "code",
  cpp: "code",
  h: "code",
  cs: "code",
  java: "code",
  json: "code",
  toml: "code",
  yaml: "code",
  yml: "code",
  html: "code",
  css: "code",
  xml: "code",
  // Disk images / VM
  vhdx: "disk",
  vhd: "disk",
  iso: "disk",
  img: "disk",
  vmdk: "disk",
  wim: "disk",
  esd: "disk",
  // Cache / temp / logs
  tmp: "cache",
  temp: "cache",
  log: "cache",
  cache: "cache",
  dmp: "cache",
  bak: "cache",
  map: "cache",
  pyc: "cache",
};

function hashString(str: string): number {
  let h = 2166136261;
  for (let i = 0; i < str.length; i += 1) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 16777619);
  }
  return h >>> 0;
}

/**
 * Returns the Fluent 2 CSS variable token for a file extension.
 * Shared across DOM (File types swatches, TreeGrid icons) and Canvas (Treemap).
 */
export function getExtColorToken(ext: string): string {
  const clean = ext.toLowerCase();
  if (!clean) {
    return CATEGORY_TOKENS.other;
  }
  const cat = EXT_CATEGORY[clean];
  if (cat) {
    return CATEGORY_TOKENS[cat];
  }
  const idx = hashString(clean) % FALLBACK_PALETTE_TOKENS.length;
  return FALLBACK_PALETTE_TOKENS[idx];
}

const VAR_RE = /^var\(\s*(--[^,\s)]+)/;

/**
 * Resolves a Fluent `tokens.*` CSS variable (e.g. `var(--colorPaletteBlueBorderActive)`)
 * against the active FluentProvider's computed styles for Canvas 2D rendering.
 */
export function resolveTokenColor(
  tokenVar: string,
  el?: Element | null
): string {
  if (typeof window === "undefined") return tokenVar;
  const match = VAR_RE.exec(tokenVar);
  if (!match) return tokenVar;
  const target = el ?? document.documentElement;
  const resolved = window
    .getComputedStyle(target)
    .getPropertyValue(match[1])
    .trim();
  return resolved || tokenVar;
}

/**
 * Convenience helper for Canvas callers to get the resolved color for a file extension.
 */
export function getExtColor(ext: string, el?: Element | null): string {
  const token = getExtColorToken(ext);
  return el ? resolveTokenColor(token, el) : token;
}

export function formatExtLabel(ext: string): string {
  return ext ? `.${ext}` : "(no extension)";
}
