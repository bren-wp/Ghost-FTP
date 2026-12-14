#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { validateVersionTrain } from "./version-policy.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const checkOnly = process.argv.includes("--check");
const nextIndex = process.argv.indexOf("--check-next");
const baseVersion = nextIndex >= 0 ? process.argv[nextIndex + 1] : null;
const config = JSON.parse(fs.readFileSync(path.join(root, "version.json"), "utf8"));
const { version, previousVersion, previousPublishedVersion, build, releaseDate, legacyVersion, legacyDisplay } = config;
const semverPattern = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;

if (!semverPattern.test(version)) throw new Error(`invalid SemVer: ${version}`);
// Fail before merge rather than blocking publication after a fully green CI.
// Development-only source cycles use the preview channel; stable may be used
// only when its separate release acceptance is evidenced.
if (!["preview", "stable"].includes(config.channel)) {
  throw new Error(`Unsupported release channel: ${String(config.channel || "missing")}. Use preview or stable.`);
}
if (previousVersion && !semverPattern.test(previousVersion)) {
  throw new Error(`invalid previous SemVer: ${previousVersion}`);
}
if (previousVersion === version) {
  throw new Error("previousVersion must not equal the active version");
}
if (previousPublishedVersion && !semverPattern.test(previousPublishedVersion)) {
  throw new Error(`invalid previous published SemVer: ${previousPublishedVersion}`);
}
if (previousPublishedVersion === version) {
  throw new Error("previousPublishedVersion must not equal the active version");
}
if (previousVersion) validateVersionTrain(previousVersion, version);

const drift = [];
const read = (rel) => fs.readFileSync(path.join(root, rel), "utf8");
const apply = (rel, next) => {
  const file = path.join(root, rel);
  const current = fs.readFileSync(file, "utf8");
  const normalize = (value) => value.replace(/\r\n/g, "\n");
  if (normalize(current) === normalize(next)) return;
  if (checkOnly) drift.push(rel);
  else { fs.writeFileSync(file, next); console.log(`updated ${rel}`); }
};
const updateJson = (rel, mutate) => {
  const json = JSON.parse(read(rel));
  mutate(json);
  apply(rel, JSON.stringify(json, null, 2) + "\n");
};
const replaceRequired = (text, pattern, replacement, rel) => {
  if (!pattern.test(text)) throw new Error(`${rel}: expected pattern missing`);
  pattern.lastIndex = 0;
  return text.replace(pattern, replacement);
};

updateJson("ghostftp-desktop/package.json", (j) => { j.version = version; });
updateJson("ghostftp-desktop/package-lock.json", (j) => {
  j.version = version;
  if (j.packages?.[""]) j.packages[""].version = version;
});
for (const rel of [
  "ghostftp-desktop/src-tauri/Cargo.toml",
  "ghostftp-desktop/src-tauri/ghostftp-agent-proto/Cargo.toml",
  "ghostftp-desktop/src-tauri/ghostftp-agentd/Cargo.toml",
]) {
  apply(rel, replaceRequired(read(rel), /^version = "[^"]+"$/m, `version = "${version}"`, rel));
}
// Changing the four local workspace package versions must never trigger a
// registry-wide re-resolution: update ONLY their Cargo.lock version records.
// Preserve every third-party version, checksum and dependency edge unchanged.
// cargo metadata --locked subsequently validates the resulting lock graph.
{
  const rel = "ghostftp-desktop/src-tauri/Cargo.lock";
  const workspacePackages = new Set([
    "ghostftp", "ghostftp-agent-proto", "ghostftp-agentd",
  ]);
  let found = 0;
  const lock = read(rel).replace(
    /^(\[\[package\]\]\r?\nname = "([^"]+)"\r?\nversion = ")([^"]+)(")/gm,
    (original, prefix, name, lockedVersion, suffix) => {
      if (!workspacePackages.has(name)) return original;
      if (lockedVersion !== version && lockedVersion !== previousVersion) {
        throw new Error(`${rel}: unexpected locked version ${lockedVersion} for ${name}`);
      }
      found += 1;
      return prefix + version + suffix;
    },
  );
  if (found !== workspacePackages.size) {
    throw new Error(`${rel}: expected three local workspace package records, found ${found}`);
  }
  apply(rel, lock);
}

updateJson("ghostftp-desktop/src-tauri/tauri.conf.json", (j) => { j.version = version; });

{
  const rel = "ghostftp-desktop/src/lib/release.ts";
  let text = read(rel);
  for (const [pattern, value] of [
    [/PRODUCT_VERSION = "[^"]+"/, `PRODUCT_VERSION = "${version}"`],
    [/PRODUCT_VERSION_DISPLAY = "[^"]+"/, `PRODUCT_VERSION_DISPLAY = "${version}"`],
    [/PRODUCT_VERSION_BADGE = "[^"]+"/, `PRODUCT_VERSION_BADGE = "${version}"`],
    [/PRODUCT_BUILD = "[^"]+"/, `PRODUCT_BUILD = "${build}"`],
    [/PRODUCT_RELEASE_DATE = "[^"]+"/, `PRODUCT_RELEASE_DATE = "${releaseDate}"`],
  ]) text = replaceRequired(text, pattern, value, rel);
  apply(rel, text);
}
for (const rel of ["tools/ghostftp-runtime/main.go", "tools/ghostftp-installer/main.go"]) {
  apply(rel, replaceRequired(read(rel), /const version = "[^"]+"/, `const version = "${version}"`, rel));
}
// Keep the legacy Windows compatibility installer information consistent
// with the actual product version and advertised desktop language registry.
{
  const rel = "tools/ghostftp-installer/site/index.html";
  const localeSource = read("ghostftp-desktop/src/lib/i18n.ts");
  const match = localeSource.match(/^export const APP_LOCALES = \[([^\]]+)\] as const;/m);
  if (!match) throw new Error("Cannot resolve the advertised desktop language registry");
  const languageCount = [...match[1].matchAll(/"[^"]+"/g)].length;
  let installer = read(rel);
  installer = replaceRequired(
    installer, /<dt>Version<\/dt><dd>[^<]+<\/dd>/,
    `<dt>Version</dt><dd>${version}</dd>`, rel
  );
  installer = replaceRequired(
    installer, /<dt>Languages<\/dt><dd>[^<]+<\/dd>/,
    `<dt>Languages</dt><dd>${languageCount} interface languages</dd>`, rel
  );
  apply(rel, installer);
}
updateJson("updates/latest.template.json", (j) => {
  j.version = version;
  j.notes = `Ghost FTP ${version}`;
  j.platforms["windows-x86_64"].url =
    `https://github.com/bren-wp/Ghost-FTP/releases/download/v${version}/GhostFTP-Windows-x64-Setup-v${version}.exe`;
  j.platforms["linux-x86_64"].url =
    `https://github.com/bren-wp/Ghost-FTP/releases/download/v${version}/GhostFTP-Linux-x86_64-v${version}.AppImage`;
});

// Synchronize the maintained version headers only; preserve historical audit
// evidence, release notes, and provider/test acceptance statements.
if (previousPublishedVersion) {
  const label = config.channel === "stable" ? "Stable" : "Preview";
  for (const rel of [
    "docs/cloud/PROVIDERS.md",
    "docs/qa/CLOUD_E2E.md",
    "docs/qa/INSTALLER.md",
    "docs/status/PRODUCTION_READINESS.md",
  ]) {
    let source = read(rel);
    source = replaceRequired(
      source,
      /^(> \*\*Active development source:\*\* Ghost FTP )\d+\.\d+\.\d+ (?:Stable|Preview)/m,
      (_, prefix) => prefix + version + " " + label,
      rel,
    );
    // The publication date is historical evidence, not the current build date.
    // If the predecessor changes, remove its old date rather than guessing.
    source = replaceRequired(
      source,
      /^(> \*\*Previous canonical release:\*\* v)(\d+\.\d+\.\d+)([^\r\n]*)/m,
      (_, prefix, old, suffix) => prefix + previousPublishedVersion + (old === previousPublishedVersion ? suffix : "."),
      rel,
    );
    source = source.replace(
      /^(> \*\*Active source:\*\* Ghost FTP v?)\d+\.\d+\.\d+ (?:Stable|Preview)/m,
      (_, prefix) => prefix + version + " " + label,
    );
    source = source.replace(/^> \*\*Active source:\*\*[^\r\n]*$/m, line => line.replace(
      /(\*\*Previous(?:ly published| canonical) release:\*\* v)(\d+\.\d+\.\d+)( \([^\r\n)]*\))?/,
      (_, prefix, old, date = "") => prefix + previousPublishedVersion + (old === previousPublishedVersion ? date : ""),
    ));
    if (rel === "docs/status/PRODUCTION_READINESS.md") {
      source = source.replace(/^# Ghost FTP \d+\.\d+\.\d+ — desktop production-readiness assessment$/m,
        "# Ghost FTP " + version + " — desktop production-readiness assessment");
    }
    apply(rel, source);
  }
}

function alignOperational(source, version, previousPublishedVersion, previousVersion, channel) {
  const label = channel === "stable" ? "Stable" : "Preview";
  const active = /((?:Ghost FTP v?|Development candidate:\*\* v|Current development edition: \*\*|Current development line: |Active source\/release cycle:\*{0,2} (?:Ghost FTP )?\*{0,2}))(\d+\.\d+\.\d+)(?= (?:Stable|Preview)|[.*\n])/g;
  return source.split("\n").map(line => {
    if (/^(?:> \*\*(?:Ghost FTP v\d|Current source:)|\*\*(?:Source version:|Development candidate:)|Current development edition:|Current development line:|- \*{0,2}Active source\/release cycle:)/.test(line)) {
      line = line.replace(active, (_, prefix) => prefix + version);
      line = line.replace(/(\d+\.\d+\.\d+ )(?:Stable|Preview)(?=-channel|\b)/, "$1"+label);
      line = line.replace(/((?:Previous public release|Last public release|previously published|Previous published canonical release):? (?:\*\*)?v?)(\d+\.\d+\.\d+)( \([^)]*\))?/gi, (_, prefix, old, date = "") => prefix + previousPublishedVersion + (old === previousPublishedVersion ? date : ""));
      line = line.replace(/(The previous canonical Stable release is v)\d+\.\d+\.\d+/g, (_, prefix) => prefix + previousPublishedVersion);
      line = line.replace(/(`docs\/releases\/)\d+\.\d+\.\d+(\.md`)/g, (_, prefix, suffix) => prefix + previousPublishedVersion + suffix);
    }
    line = line.replace(/(Previous canonical release:[^\n\d]*)(\d+\.\d+\.\d+)/gi, (_, prefix) => prefix + previousPublishedVersion);
    if (/^- Previous source version:/.test(line)) line = "- Previous source version: **"+previousVersion+"**.";
    return line;
  }).join("\n");
}

if (previousPublishedVersion && previousVersion) {
  for (const rel of [
  "ghostftp-desktop/README.md",
  "docs/README.md",
  "docs/build/STATUS.md",
  "docs/ROADMAP.md",
  "docs/product/ROADMAP.md",
  "docs/audits/CODE.md",
  "docs/audits/PROJECT.md",
  "docs/audits/SECURITY.md",
  "docs/releases/VERSIONING.md",
  "docs/product/FEATURES.md",
  "docs/product/STATUS_AND_NEXT.md"
]) {
    apply(rel, alignOperational(read(rel), version, previousPublishedVersion, previousVersion, config.channel));
  }
  const rel = "docs/release/PROCESS.md";
  const label = config.channel === "stable" ? "Stable" : "Preview";
  let source = replaceRequired(
    read(rel),
    /^(\*\*Active source:\*\* )\d+\.\d+\.\d+ (?:Stable|Preview)/m,
    (_, prefix) => prefix + version + " " + label,
    rel,
  );
  source = replaceRequired(
    source,
    /(\*\*Previous canonical public release:\*\* v)(\d+\.\d+\.\d+)( \([^\r\n)]*\))?/,
    (_, prefix, old, date = "") => prefix + previousPublishedVersion + (old === previousPublishedVersion ? date : ""),
    rel,
  );
  apply(rel, source);
}

// Keep the marketing footer tied to the declared published predecessor and
// active source, without relabelling historical screenshots or adding links.
if (previousPublishedVersion) {
  const rel = "README.md";
  const source = read(rel);
  const footer = /^<sub>Published version: \d+\.\d+\.\d+ · Current development version: \d+\.\d+\.\d+<\/sub>$/gm;
  if ([...source.matchAll(footer)].length !== 1) {
    throw new Error(`${rel}: expected exactly one version footer`);
  }
  apply(rel, source.replace(footer,
    `<sub>Published version: ${previousPublishedVersion} · Current development version: ${version}</sub>`));
}

// Documentation screenshots intentionally stay pinned to the newest published
// release. Development version bumps must not relabel release-proven imagery
// before that version is actually published.

const parseSemver = (v) => {
  const m = semverPattern.exec(v);
  if (!m) throw new Error(`invalid version: ${v}`);
  return m.slice(1).map(Number);
};
const compareSemver = (left, right) => {
  const a = parseSemver(left);
  const b = parseSemver(right);
  for (let index = 0; index < 3; index += 1) {
    if (a[index] !== b[index]) return a[index] > b[index] ? 1 : -1;
  }
  return 0;
};

// Always validate the public-release lineage, including during automatic
// metadata synchronization (which does not pass --check-next).
if (previousPublishedVersion && compareSemver(previousPublishedVersion, version) >= 0) {
  throw new Error("previousPublishedVersion must be older than active source version");
}
if (previousPublishedVersion && previousVersion && compareSemver(previousPublishedVersion, previousVersion) > 0) {
  throw new Error("previousPublishedVersion must not be ahead of the previous development source");
}

if (baseVersion) {
  const relation = compareSemver(version, baseVersion);
  if (relation < 0) {
    throw new Error(`invalid version rollback ${baseVersion} -> ${version}`);
  }
  if (relation > 0 && previousVersion !== baseVersion) {
    throw new Error(
      `new development version ${version} must declare previousVersion ${baseVersion}; found ${previousVersion || "none"}`,
    );
  }
}
const notes = path.join(root, "docs", "releases", `${version}.md`);
if (!fs.existsSync(notes)) drift.push(path.relative(root, notes));
if (checkOnly && drift.length) {
  console.error("Version metadata drift detected:");
  for (const rel of drift) console.error(` - ${rel}`);
  process.exit(1);
}
