interface CategoryColor {
  light: string;
  dark: string;
}

const CATEGORY_COLORS: Record<string, CategoryColor> = {
  video: { light: "#2B6CB0", dark: "#4A90D9" },
  image: { light: "#2F855A", dark: "#48BB78" },
  audio: { light: "#B7791F", dark: "#D69E2E" },
  archive: { light: "#C05621", dark: "#DD6B20" },
  exec: { light: "#C53030", dark: "#E55353" },
  doc: { light: "#6B46C1", dark: "#9F7AEA" },
  code: { light: "#0987A0", dark: "#38B2AC" },
  disk: { light: "#97266D", dark: "#D53F8C" },
  cache: { light: "#718096", dark: "#8C9BAB" },
  other: { light: "#5A6B7C", dark: "#738699" },
};

const EXT_CATEGORY: Record<string, keyof typeof CATEGORY_COLORS> = {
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

export function getExtColor(ext: string, isDark: boolean): string {
  const clean = ext.toLowerCase();
  if (!clean) {
    return isDark ? CATEGORY_COLORS.other.dark : CATEGORY_COLORS.other.light;
  }
  const cat = EXT_CATEGORY[clean];
  if (cat) {
    return isDark ? CATEGORY_COLORS[cat].dark : CATEGORY_COLORS[cat].light;
  }
  const h = hashString(clean) % 360;
  const s = isDark ? 48 : 52;
  const l = isDark ? 52 : 44;
  return `hsl(${h}, ${s}%, ${l}%)`;
}

export function formatExtLabel(ext: string): string {
  return ext ? `.${ext}` : "(no extension)";
}
