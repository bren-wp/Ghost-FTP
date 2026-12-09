// Ghost FTP by Brendigo
import { test } from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import {
  walk,
  audit, privateSymbolCandidates, rustTestModuleRanges,
} from "./full-dead-code-audit.mjs";

const temporary = (callback) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "ghostftp-desktop-audit-"));
  const put = (name, content) => {
    const location = path.join(root, name);
    fs.mkdirSync(path.dirname(location), {recursive: true});
    fs.writeFileSync(location, content);
  };
  try { callback(root, put); }
  finally { fs.rmSync(root, {recursive: true, force: true}); }
};

test("maintained platform entrypoints are checked and symlink recursion is blocked", () => temporary((root, put) => {
  put("ghostftp-desktop/src/main.tsx", "export {}");
  put("ghostftp-desktop/src-tauri/src/lib.rs", "pub fn work() {}");
  put("tools/ghostftp-installer/main.go", "package main\nfunc main() {}");
  put("tools/ghostftp-runtime/main.go", "package main\nfunc main() {}");
  put("docs/build/STATUS.md", "documentation is a source file");
  assert.deepEqual(audit(root).entrypointBlockers, []);
  assert.equal(audit(root).counts.go, 2);
  fs.symlinkSync(root, path.join(root, "ghostftp-desktop", "loop"), "dir");
  assert.equal(walk(root).length, 5);
  fs.rmSync(path.join(root, "ghostftp-desktop/src/main.tsx"));
  assert.deepEqual(audit(root).entrypointBlockers, ["React main.tsx missing"]);
}));

test("source symbol audit is advisory across Rust, TypeScript and Go", () => {
  assert.deepEqual(privateSymbolCandidates([["src/engine.rs","fn orphan_worker() {}"]], "rust").map(x=>x.name), ["orphan_worker"]);
  assert.deepEqual(privateSymbolCandidates([["src/ui.ts","const orphanArrow = () => 1;"]], "typescript").map(x=>x.name), ["orphanArrow"]);
  assert.deepEqual(privateSymbolCandidates([["tools/main.go","func unusedWorker() {}"]], "go").map(x=>x.name), ["unusedWorker"]);
  assert.deepEqual(privateSymbolCandidates([["tools/main.go","func main() {}\nfunc init() {}"]], "go"), []);
  assert.throws(() => privateSymbolCandidates([], "java"), /Unknown symbol audit language/);
});

test("Rust production and test module scopes remain distinct", () => {
  const rust = `fn before() {}
#[cfg(test)]
mod tests {
  #[test]
  fn unitTest() { let json = "{not-a-module-brace}"; }
  fn helperOnlyForTests() {}
  // irrelevant closing brace: }
}
fn after() {}
#[tokio::test]
async fn asyncTest() {}
fn last() {}`;
  assert.equal(rustTestModuleRanges(rust).length, 1);
  assert.deepEqual(privateSymbolCandidates([["src/lib.rs", rust]], "rust").map(x=>x.name), ["before", "after", "last"]);
});

test("Rust test-module boundaries survive nested comments, character literals and raw strings", () => {
  const source = [
    "fn before() {}",
    "#[cfg(test)]",
    "mod tests {",
    "  /* outer { /* nested } */ still { */",
    "  const CLOSE: char = '}';",
    "  let data = r###\"} quote \"## still raw }\"###;",
    "  fn internalOnly() {}",
    "}",
    "fn after() {}",
  ].join("\n");
  assert.deepEqual(privateSymbolCandidates([["src/lib.rs", source]], "rust").map(x => x.name), ["before", "after"]);
});
test("whole-project inventory sees desktop scripts and excludes generated files", () => temporary((root, put) => {
  for (const [name, content] of [
    ["ghostftp-desktop/src/main.tsx", "function unusedUi() {}"],
    ["ghostftp-desktop/src-tauri/src/lib.rs", "fn unusedRust() {}"],
    ["ghostftp-desktop/src-tauri/tests/protocol_e2e.rs", "#[test]\nfn realTest() {}"],
    ["ghostftp-desktop/src-tauri/src/bridge/tests.rs", "fn embeddedUnitTestOnly() {}"],
    ["tools/ghostftp-installer/main.go", "package main\nfunc main() {}\nfunc unusedInstaller() {}"],
    ["tools/ghostftp-runtime/main.go", "package main\nfunc main() {}"],
    ["ghostftp-desktop/target/generated.rs", "generated"],
  ]) put(name, content);
  const report = audit(root);
  assert.deepEqual(report.entrypointBlockers, []);
  assert.ok(report.advisoryPrivateSymbols.desktopRust.some(x=>x.name==="unusedRust"));
  assert.ok(!report.advisoryPrivateSymbols.desktopRust.some(x=>x.name==="realTest"));
  assert.ok(!report.advisoryPrivateSymbols.desktopRust.some(x=>x.name==="embeddedUnitTestOnly"));
  assert.ok("desktopTypeScript" in report.advisoryPrivateSymbols);
  assert.ok("installerRuntimeGo" in report.advisoryPrivateSymbols);
  assert.equal(report.counts.rust, 3);
}));

test("obsolete mock server automation remains prohibited", () => {
  const scriptsDir = path.resolve("ghostftp-desktop/scripts");
  const old = walk(scriptsDir).filter(p => /\.(?:mjs|js)$/.test(p) && /npm[^\n]*dev:mock/.test(fs.readFileSync(p, "utf8")));
  assert.deepEqual(old, []);
});

test("PHP and native source references protect operational scripts from false positives", () => temporary((root, put) => {
  put("tools/helper.sh", "#!/bin/sh\nexit 0\n");
  put("tools/native-only.py", "print(1)");
  put("update.ghostftp.com/catalog.php", "<?php /* tools/helper.sh */");
  put("tools/native.c", "/* tools/native-only.py */");
  const report = audit(root);
  assert.equal(report.counts.php, 1);
  assert.deepEqual(report.candidateFiles.operationalScripts, []);
}));

test("stacked Rust test attributes remain harness entrypoints", () => {
  const source = [
    "#[test]", "#[ignore = \"native vault fixture\"]", "fn nativeAnchor() {}",
    "fn unusedProduction() {}", "#[tokio::test(flavor = \"multi_thread\")]",
    "#[ignore]", "async fn asyncFixture() {}", "fn anotherProduction() {}",
  ].join("\n");
  assert.deepEqual(privateSymbolCandidates([["src/lib.rs", source]], "rust").map(x => x.name),
    ["unusedProduction", "anotherProduction"]);
});

test("only Python tests covered by explicit CI discovery are classified as entrypoints", () => temporary((root, put) => {
  put(".github/workflows/quality.yml", "steps:\n  - run: python3 -m unittest discover -s tools/recovery-vm -p 'test_*.py'\n");
  put("tools/recovery-vm/test_safety.py", "import unittest");
  put("tools/recovery-vm/helper.py", "print(1)");
  put("tools/other/test_orphan.py", "import unittest");
  const report = audit(root);
  assert.deepEqual(report.discoveredTestEntrypoints, ["tools/recovery-vm/test_safety.py"]);
  assert.deepEqual(report.candidateFiles.operationalScripts,
    ["tools/other/test_orphan.py", "tools/recovery-vm/helper.py"]);
}));
