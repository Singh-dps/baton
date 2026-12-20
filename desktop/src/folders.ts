const FOLDERS_KEY = "baton.folders";

export function loadFolders(): string[] {
  try {
    const raw = localStorage.getItem(FOLDERS_KEY);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    return parsed.filter((item): item is string => typeof item === "string" && isFolderPath(item));
  } catch {
    return [];
  }
}

export function saveFolders(paths: string[]): void {
  localStorage.setItem(FOLDERS_KEY, JSON.stringify(paths));
}

export function isFolderPath(path: string): boolean {
  if (path.includes("\0")) return false;
  return /^\/[^/]/.test(path) || /^[A-Za-z]:[\\/].+/.test(path) || /^\\\\[^\\]+\\[^\\]+/.test(path);
}

export function folderName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).at(-1) ?? path;
}

export function folderParent(path: string): string {
  const clean = path.replace(/[\\/]+$/, "");
  const cut = Math.max(clean.lastIndexOf("/"), clean.lastIndexOf("\\"));
  if (cut === 2 && clean[1] === ":") return clean.slice(0, 3);
  return cut <= 0 ? "/" : clean.slice(0, cut);
}

export function rememberFolder(paths: string[], path: string): string[] {
  return [path, ...paths.filter((item) => item !== path)];
}
