#!/usr/bin/env node
// Ghost FTP by Brendigo
/**
 * Conservative repository-wide dead-code inventory.
 * No file or public API is deleted automatically. Compiler, runtime, OS and
 * compatibility evidence is required before acting on advisory candidates.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const ignoredDirs = new Set([".git", "node_modules", ".gradle", ".build", "build", "target", "dist", ".idea", "coverage"]);
const posix = (value) => value.replaceAll("\\", "/");

export function walk(directory) {
  if (!fs.existsSync(directory)) return [];
  const result = [];
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const next = path.join(directory, entry.name);
    if (entry.isSymbolicLink()) continue;
    if (entry.isDirectory()) {
      // docs/build is tracked documentation, unlike generated build outputs.
      if (ignoredDirs.has(entry.name) && !(entry.name === "build" && path.basename(directory) === "docs")) continue;
      result.push(...walk(next));
    } else if (entry.isFile()) result.push(next);
  }
  return result;
}

/**
 * Find the actual lexical brace span of Rust #[cfg(test)] mod blocks.
 * The old implementation suppressed every subsequent production function
 * after the first test module, including functions declared OUTSIDE it.
 * This matcher is conservative: it excludes obvious test modules, never
 * deletes code, and returns advisory symbols for compiler verification.
 */
export function rustTestModuleRanges(source) {
  const ranges = [];
  const headers = /#\[\s*cfg\s*\(\s*test\s*\)\s*\]\s*(?:#\[[^\]]+\]\s*)*mod\s+\w+\s*\{/g;
  for (const header of source.matchAll(headers)) {
    const start = source.indexOf("{", header.index);
    if (start < 0) continue;
    let depth = 0;
    let finish = source.length;
    let mode = "code";
    let blockDepth = 0;
    for (let index = start; index < source.length; index++) {
      const ch = source[index], next = source[index + 1];
      if (mode === "line") { if (ch === "\n") mode = "code"; continue; }
      if (mode === "block") {
        if (ch === "/" && next === "*") { blockDepth++; index++; continue; }
        if (ch === "*" && next === "/") {
          blockDepth--;
          if (blockDepth === 0) mode = "code";
          index++;
        }
        continue;
      }
      if (mode === "string") {
        if (ch === "\\") { index++; continue; }
        if (ch === '"') mode = "code";
        continue;
      }
      if (ch === "/" && next === "/") { mode = "line"; index++; continue; }
      if (ch === "/" && next === "*") { mode = "block"; blockDepth = 1; index++; continue; }
      if (ch === "r" && (next === '"' || next === "#")) {
        let quote = index + 1;
        while (source[quote] === "#") quote++;
        if (source[quote] === '"') {
          const terminator = '"' + "#".repeat(quote - index - 1);
          const end = source.indexOf(terminator, quote + 1);
          if (end === -1) break;
          index = end + terminator.length - 1;
          continue;
        }
      }
      if (ch === "'") {
        const character = /^'(?:\\.|[^\\'])'/.exec(source.slice(index));
        if (character) { index += character[0].length - 1; continue; }
      }
      if (ch === '"') { mode = "string"; continue; }
      if (ch === "{") depth++;
      else if (ch === "}" && --depth === 0) {
        finish = index + 1;
        break;
      }
    }
    ranges.push([header.index, finish]);
  }
  return ranges;
}

/**
 * Symbol-level advisory scan for ALL maintained native/source languages.
 * A sole textual mention of a private function is a review candidate, NOT
 * a proof of unreachability: reflection, callbacks, build tags, macros and
 * selectors are deliberate blind spots. Preserve platform entrypoints.
 */
function hasRustTestAttribute(source, offset) {
  // Walk backwards through the adjacent attribute stack. Stop at any
  // production statement, so an earlier test cannot hide a later function.
  const lines = source.slice(0, offset).trimEnd().split(/\r?\n/);
  for (let index = lines.length - 1; index >= 0; index--) {
    const line = lines[index].trim();
    if (!line) continue;
    if (!/^#\[[^\]\n]*\]$/.test(line)) break;
    if (/^#\[\s*(?:cfg\s*\(\s*test\s*\)|(?:tokio::)?test(?:\s*\([^\]\n]*\))?)\s*\]$/.test(line)) return true;
  }
  return false;
}

export function privateSymbolCandidates(entries, language, external = []) {
  const patterns = {

    rust: /^\s*(?:(?:pub\((?:crate|super|self)\)\s+)?)(?:async\s+)?fn\s+([A-Za-z_]\w*)\s*\(/gm,
    // Include unexported arrow callbacks as advisory symbols, in addition
    // to ordinary local functions. Dynamic UI consumers still need review.
    typescript: /^\s*(?:(?!export\b)(?:async\s+)?function\s+([A-Za-z_]\w*)\s*\(|(?:const|let)\s+([A-Za-z_]\w*)\s*=\s*(?:async\s*)?(?:\([^)]*\)|[A-Za-z_]\w*)\s*=>)/gm,
    go: /^func\s+(?:\([^)]*\)\s*)?([a-z_]\w*)\s*\(/gm,
  };
  const pattern = patterns[language];
  if (!pattern) throw new Error("Unknown symbol audit language: " + language);
  // Count whole identifiers in a single pass rather than rescanning the
  // combined repository source for every private function.
  const names = new Set(entries.flatMap(([, code]) =>
    [...code.matchAll(pattern)].map(m => m[1] || m[2])));
  const occurrences = new Map();
  for (const [, code] of [...entries, ...external]) {
    for (const match of code.matchAll(/\b\w+\b/g)) {
      const name = match[0];
      if (names.has(name)) occurrences.set(name, Math.min(2, (occurrences.get(name) || 0) + 1));
    }
  }
  const testRanges = language === "rust"
    ? new Map(entries.map(([file, source]) => [file, rustTestModuleRanges(source)]))
    : new Map();
  const reserved = new Set(["init", "main", "body"]);
  return entries.flatMap(([file, source]) => [...source.matchAll(pattern)]
    .filter((m) => !reserved.has(m[1] || m[2]))
    // Inspect the entire contiguous attribute stack, including #[ignore]
    // between #[test] and fn. Never classify harness entrypoints as dead.
    .filter((m) => language !== "rust" ||
      (!(testRanges.get(file) || []).some(([start, end]) =>
        m.index >= start && m.index < end) &&
       !hasRustTestAttribute(source, m.index)))
    .filter((m) => {
      const name = m[1] || m[2];
      return occurrences.get(name) === 1;
    }).map((m) => ({
      file,
      name: m[1] || m[2],
      line: source.slice(0, m.index).split("\n").length,
      reason: "Single textual mention of nonpublic function across source and tests; callback/reflection/macro/build-tag references must be inspected before removal",
    })));
}

export function audit(directory = root) {
  const files = walk(directory);
  const inside = (prefix) => path.join(directory, prefix);
  const go = files.filter((p) => /\/tools\/ghostftp-(?:installer|runtime)\/.*\.go$/.test(posix(p)));
  const goSources = go.filter((p) => !p.endsWith("_test.go"))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const goTests = go.filter((p) => p.endsWith("_test.go"))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const rust = files.filter((p) => p.startsWith(inside("ghostftp-desktop/src-tauri/")) && p.endsWith(".rs"));
  // Rust integration tests are binaries with harness-registered #[test]
  // entrypoints, never production functions. Include them as references,
  // but never report their own test functions as unused application code.
  const rustTests = rust.filter((p) => /\/(?:tests|test)\/|\/tests\.rs$/.test(posix(p)))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const rustSources = rust.filter((p) => !/\/(?:tests|test)\/|\/tests\.rs$/.test(posix(p)))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const typescript = files.filter((p) => p.startsWith(inside("ghostftp-desktop/")) && /\.(?:ts|tsx)$/.test(p));
  const tsSources = typescript.filter((p) => !/\.(?:test|spec)\.(?:ts|tsx)$/.test(p))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const tsTests = typescript.filter((p) => /\.(?:test|spec)\.(?:ts|tsx)$/.test(p))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  const scripts = files.filter((p) => /\.(?:sh|mjs|py)$/.test(p) &&
    [".github/scripts/", "ghostftp-desktop/scripts/", "updates/scripts/", "tools/"]
      .some((prefix) => p.startsWith(inside(prefix))));
  const refs = files.filter((p) => /\.(?:md|mjs|js|json|yaml|yml|sh|py|kts|rs|kt|ts|tsx|php|html|css|go|c|h|toml)$/.test(p))
    .map((p) => [posix(path.relative(directory, p)), fs.readFileSync(p, "utf8")]);
  // unittest discover loads test_*.py by convention, not filename
  // references. Recognize actual CI discovery commands for each directory.
  const discoveredTestDirs = new Set(refs
    .filter(([file]) => /^\.github\/workflows\/.*\.ya?ml$/.test(file))
    .flatMap(([, text]) => [...text.matchAll(
      /^\s*(?:(?:-\s*)?run:\s*)?python3?\s+-m\s+unittest\s+discover\s+-s\s+([A-Za-z0-9_./-]+)\s+-p\s+['"]test_\*\.py['"]\s*$/gm
    )].map(match => match[1].replace(/^\.\//, "").replace(/\/$/, ""))));
  const discoveredTests = scripts.map(file => posix(path.relative(directory, file)))
    .filter(file => /^test_.*\.py$/.test(path.posix.basename(file)) &&
      discoveredTestDirs.has(path.posix.dirname(file))).sort();
  const discovered = new Set(discoveredTests);
  const possibleUnreferencedScripts = scripts.filter((file) => {
    const relative = posix(path.relative(directory, file));
    const name = path.basename(file);
    return !discovered.has(relative) &&
      !refs.some(([other, text]) => other !== relative && (text.includes(relative) || text.includes(name)));
  }).map((p) => posix(path.relative(directory, p))).sort();
  const blockers = [];
  for (const name of ["ghostftp-installer", "ghostftp-runtime"]) {
    if (!go.some((p) => posix(p).endsWith("/" + name + "/main.go"))) blockers.push("Go tool entrypoint missing: " + name);
  }
  if (!rust.some((p) => posix(p).endsWith("/src/lib.rs"))) blockers.push("Tauri lib.rs missing");
  if (!typescript.some((p) => posix(p).endsWith("/src/main.tsx"))) blockers.push("React main.tsx missing");
  return {
    method: "Source-level conservative reference inventory; CANDIDATES are not proven dead code",
    counts: {
      workingTreeFiles: files.length,
      typescript: typescript.length,
      rust: rust.length,
      go: go.length,
      operationalScripts: scripts.length,
      php: files.filter((p) => p.endsWith(".php")).length,
    },
    candidateFiles: {
      operationalScripts: possibleUnreferencedScripts,
    },
    discoveredTestEntrypoints: discoveredTests,
    advisoryPrivateSymbols: {
      desktopRust: privateSymbolCandidates(rustSources, "rust", rustTests),
      desktopTypeScript: privateSymbolCandidates(tsSources, "typescript", tsTests),
      installerRuntimeGo: privateSymbolCandidates(goSources, "go", goTests),
    },
    entrypointBlockers: blockers,
    requiredFollowUp: [
      "TS/Rust graph: npm run check:dead, cargo check/test/clippy on all targets and features",
      "Go: go test, go vet and GOOS-specific build tags",
      "Shell/CI: references, platform builds, release and rollback workflow",
      "Only delete after compiler evidence plus dynamic compatibility and user-data review",
    ],
  };
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const result = audit();
  if (process.argv.includes("--json")) console.log(JSON.stringify(result, null, 2));
  else {
    console.log("Full repository source inventory: " + JSON.stringify(result.counts));
    console.log("Candidate counts (scripts): " +
      Object.values(result.candidateFiles).map((items) => items.length).join("/"));
    console.log("Advisory candidates MUST NOT be removed solely from this report.");
    console.log("Unreferenced nonpublic function candidates by platform: " +
      Object.entries(result.advisoryPrivateSymbols).map(([name, items]) =>
        name + "=" + items.length).join(", "));
    for (const file of result.candidateFiles.operationalScripts) console.log("Review script: " + file);
    for (const candidates of Object.values(result.advisoryPrivateSymbols)) {
      for (const item of candidates) console.log("Review symbol: " + item.file + ":" + item.line + " " + item.name);
    }
    if (result.entrypointBlockers.length) console.error(result.entrypointBlockers.join("\n"));
  }
  if (result.entrypointBlockers.length) process.exitCode = 1;
}
