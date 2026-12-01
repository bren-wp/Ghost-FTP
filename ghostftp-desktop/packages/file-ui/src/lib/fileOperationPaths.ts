// Ghost FTP by Brendigo
// Putanje se obrađuju prema formatu udaljenog sustava, ne lokalnog OS-a.
export function isWindowsPath(path: string): boolean {
  return /^[a-zA-Z]:/.test(path) || path.startsWith("\\\\");
}

export function validLeafName(name: string, windows: boolean): boolean {
  if (!name.trim() || name === "." || name === ".." || name.includes("/") || name.includes("\0")) return false;
  if (!windows) return true;
  return !/[\\:*?"<>|\x00-\x1f]/.test(name) &&
    !/[. ]$/.test(name) &&
    !/^(?:CON|PRN|AUX|NUL|COM[1-9¹²³]|LPT[1-9¹²³])(?:\s*\.|$)/i.test(name);
}

export function siblingPath(source: string, name: string): string {
  const windows = isWindowsPath(source);
  if (!validLeafName(name, windows)) throw new Error("Enter a valid file name, not a path.");
  const slash = windows ? Math.max(source.lastIndexOf("/"), source.lastIndexOf("\\")) : source.lastIndexOf("/");
  if (slash >= 0) return source.slice(0, slash + 1) + name;
  return windows ? source.slice(0, 2) + name : name;
}

export function childPath(parent: string, name: string): string {
  const windows = isWindowsPath(parent);
  if (!validLeafName(name, windows)) throw new Error("Enter a valid folder name, not a path.");
  if (!parent || (windows && /^[a-zA-Z]:$/.test(parent))) return parent + name;
  if (parent.endsWith("/") || (windows && parent.endsWith("\\"))) return parent + name;
  return parent + (windows ? "\\" : "/") + name;
}

export function parsePermissionMode(value: string): number | null {
  return /^[0-7]{1,3}$/.test(value) ? Number.parseInt(value, 8) : null;
}
