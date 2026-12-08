#!/usr/bin/env node
// Ghost FTP by Brendigo — static inventory, never native runtime certification.
import fs from "node:fs";
import { execFileSync } from "node:child_process";
import path from "node:path";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const relative = (file) => path.relative(root, file).replaceAll("\\", "/");
function walk(dir) {
  return fs.readdirSync(dir, { withFileTypes: true })
    .flatMap((entry) => {
      const file = path.join(dir, entry.name);
      return entry.isDirectory() ? walk(file) : /\.(ts|tsx)$/.test(file) ? [file] : [];
    }).sort();
}
const files = [
  ...walk(path.join(root, "src")),
  ...walk(path.join(root, "packages/file-ui/src")),
];
const parse = (file) => ts.createSourceFile(file, fs.readFileSync(file, "utf8"),
  ts.ScriptTarget.Latest, true, file.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS);
const app = fs.readFileSync(path.join(root, "src-tauri/src/lib.rs"), "utf8");
const registration = app.match(/tauri::generate_handler!\s*\[([\s\S]*?)\]/)?.[1];
if (!registration) throw new Error("Missing native IPC registration");
const handlers = new Map(registration.split(",").map((line) => line.trim())
  .filter((line) => /^[\w:]+$/.test(line))
  .map((handler) => [handler.split("::").at(-1), handler]));
const wrapperFile = parse(path.join(root, "src/lib/ipc.ts"));
const wrappers = new Map();
const failures = [];
function visit(node, fn) {
  fn(node);
  ts.forEachChild(node, (child) => visit(child, fn));
}
visit(wrapperFile, (node) => {
  if (!ts.isCallExpression(node) || node.expression.getText(wrapperFile) !== "invoke") return;
  const literal = node.arguments[0];
  if (!literal || !ts.isStringLiteral(literal)) {
    failures.push("Non-literal IPC invoke at line " + (wrapperFile.getLineAndCharacterOfPosition(node.getStart(wrapperFile)).line + 1));
    return;
  }
  let parent = node.parent;
  while (parent && !ts.isPropertyAssignment(parent)) parent = parent.parent;
  const wrapper = parent?.name.getText(wrapperFile);
  if (!wrapper) {
    failures.push("Unmapped IPC invoke: " + literal.text);
    return;
  }
  const route = { command: literal.text, nativeHandler: handlers.get(literal.text) ?? null };
  if (!route.nativeHandler) failures.push("Unregistered IPC command: " + literal.text);
  const routes = wrappers.get(wrapper) ?? [];
  routes.push(route);
  wrappers.set(wrapper, routes);
});
const controls = [];
const callSites = [];
const keyboardBindings = [];
const interactiveTags = new Set(["button", "input", "select", "textarea", "a", "form"]);
const nativeAcceptance = () => ({ windows: "NOT_RUN", linux: "NOT_RUN" });
for (const file of files) {
  const source = parse(file);
  const location = (node) => ({ file: relative(file), line: source.getLineAndCharacterOfPosition(node.getStart(source)).line + 1 });
  const fileRoutes = new Set();
  const fileControls = [];
  visit(source, (node) => {
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
        && node.expression.expression.getText(source) === "ipc") {
      const wrapper = node.expression.name.text;
      fileRoutes.add(wrapper);
      const routes = wrappers.get(wrapper) ?? [];
      if (!routes.length) failures.push("Unknown IPC wrapper " + wrapper + " in " + relative(file));
      callSites.push({ ...location(node), wrapper, routes, nativeAcceptance: nativeAcceptance() });
    }
    if (ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) {
      const tag = node.tagName.getText(source);
      const attrs = node.attributes.properties.filter(ts.isJsxAttribute);
      const actions = attrs.filter((attr) => /^on[A-Z]/.test(attr.name.getText(source)))
        .map((attr) => ({ event: attr.name.getText(source), expression: attr.initializer?.getText(source) ?? "" }));
      const spread = node.attributes.properties.some(ts.isJsxSpreadAttribute);
      const metadata = Object.fromEntries(attrs.filter((attr) => ["aria-label","title","role","type","disabled","aria-disabled"].includes(attr.name.getText(source)))
        .map((attr) => [attr.name.getText(source), attr.initializer?.getText(source) ?? "true"]));
      if (interactiveTags.has(tag) || actions.length || metadata.role || spread) {
        fileControls.push({ ...location(node), tag, metadata, actions, spread,
          mapping: "STATIC_CANDIDATE_REQUIRES_TRACE", nativeAcceptance: nativeAcceptance() });
      }
    }
    if (ts.isCallExpression(node) && ts.isPropertyAccessExpression(node.expression)
        && node.expression.name.text === "addEventListener"
        && ts.isStringLiteral(node.arguments[0] ?? node) && /^(keydown|keyup|keypress)$/.test(node.arguments[0].text)) {
      keyboardBindings.push({ ...location(node), event: node.arguments[0].text, nativeAcceptance: nativeAcceptance() });
    }
  });
  // These are candidates in the same source file, NOT per-control call graph proof.
  for (const control of fileControls) controls.push({ ...control, sameFileIpcCandidates: [...fileRoutes].sort() });
}
const report = {
  schema: 1,
  head: execFileSync("git", ["rev-parse", "HEAD"], { cwd: root, encoding: "utf8" }).trim(),
  scope: "Static JSX controls, direct ipc call sites and literal DOM keyboard listeners. Indirect props/store calls and actual runtime results require manual tracing.",
  sourceFiles: files.length,
  registeredNativeHandlers: [...handlers.values()].sort(),
  ipcWrappers: Object.fromEntries([...wrappers].sort(([a],[b]) => a.localeCompare(b))),
  controls, callSites, keyboardBindings, failures,
};
const output = path.join(root, "../build/audit/functional-control-inventory.json");
fs.mkdirSync(path.dirname(output), { recursive: true });
fs.writeFileSync(output, JSON.stringify(report, null, 2) + "\n");
console.log("Static inventory: " + files.length + " files, " + controls.length + " controls, " +
  callSites.length + " IPC call sites, " + wrappers.size + " wrappers, " + handlers.size + " native registrations.");
if (failures.length) throw new Error(failures.join("\n"));
