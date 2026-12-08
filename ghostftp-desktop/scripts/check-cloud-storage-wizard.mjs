#!/usr/bin/env node
/**
 * Exercise the actual CloudStorageConnect profile-builder logic instead of
 * duplicating it in the test. No network or OS credentials are accessed.
 */
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
import ts from "typescript";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const src = fs.readFileSync(path.join(root, "src/components/CloudStorageConnect.tsx"), "utf8");
const compiled = ts.transpileModule(src, {
  fileName: "CloudStorageConnect.tsx",
  compilerOptions: {
    module: ts.ModuleKind.CommonJS,
    target: ts.ScriptTarget.ES2022,
    jsx: ts.JsxEmit.ReactJSX,
    esModuleInterop: true,
  },
});
assert.equal(compiled.diagnostics?.length ?? 0, 0, "TypeScript transpilation diagnostics");
const runtime = { exports: {} };
// Component dependency modules are not invoked: only the actual pure builder
// is exercised. The normal CI TypeScript build checks their types/imports.
new Function("require", "exports", "module", compiled.outputText)(
  () => ({}), runtime.exports, runtime,
);
const { buildStorageProfile } = runtime.exports;
assert.equal(typeof buildStorageProfile, "function");

const args = (provider, extra = {}) => ({
  provider, id: "test-connection-id", name: "", bucket: "my-bucket", region: "us-east-1",
  endpoint: "", username: "ACCESS_KEY_ID", secret: "TEST_SECRET_NOT_REAL", keyPath: "",
  ...extra,
});
const s3 = buildStorageProfile(args("s3"));
assert.equal(s3.protocol, "s3");
assert.equal(s3.bucket, "my-bucket");
assert.equal(s3.endpoint, undefined);
assert.deepEqual(s3.auth, { kind: "password", password: "TEST_SECRET_NOT_REAL" });
assert.equal(s3.group, "Cloud");

const b2 = buildStorageProfile(args("b2", { region: "us-west-004" }));
assert.equal(b2.protocol, "s3");
assert.equal(b2.endpoint, "https://s3.us-west-004.backblazeb2.com");
assert.equal(b2.host, "s3.us-west-004.backblazeb2.com");
assert.throws(() => buildStorageProfile(args("b2", { region: "us-west-004@evil.invalid" })));

const r2 = buildStorageProfile(args("r2", {
  endpoint: "https://example-account.r2.cloudflarestorage.com", region: "auto",
}));
assert.equal(r2.region, "auto");
assert.equal(r2.protocol, "s3");

const gcs = buildStorageProfile(args("gcs", {
  keyPath: "/protected/service-account.json", secret: "",
}));
assert.equal(gcs.protocol, "gcs");
assert.deepEqual(gcs.auth, { kind: "key", path: "/protected/service-account.json" });
assert.equal(gcs.host, "storage.googleapis.com");
assert.throws(() => buildStorageProfile(args("gcs", { keyPath: "" })));

const nc = buildStorageProfile(args("nextcloud", {
  endpoint: "https://cloud.example.com/nextcloud",
  username: "alice@example.com",
}));
assert.equal(nc.protocol, "webdav");
assert.equal(nc.endpoint, "https://cloud.example.com/nextcloud/remote.php/dav/files/alice%40example.com/");
assert.equal(nc.username, "alice@example.com");
assert.equal(buildStorageProfile(args("webdav", {
  endpoint: "https://cloud.example.com/dav/", username: "alice",
})).endpoint, "https://cloud.example.com/dav/");

for (const unsafe of [
  "http://example.com/dav", "https://user:password@example.com/dav",
  "https://example.com/?token=secret", "https://example.com/#secret",
]) {
  assert.throws(() => buildStorageProfile(args("webdav", { endpoint: unsafe })));
}
for (const invalid of ["", "../evil", "a", "three words", "my/bucket"]) {
  assert.throws(() => buildStorageProfile(args("s3", { bucket: invalid })));
}
assert.throws(() => buildStorageProfile(args("s3", { secret: "" })));
assert.throws(() => buildStorageProfile(args("s3", { endpoint: "http://localhost:9000" })));

assert.ok(src.includes('provider !== "mega" && provider !== "proton"'),
  "MEGA / Proton must stay informational until native adapters exist");
assert.ok(src.includes("ipc.probeCloudStorage(profile)"),
  "The Test Connection UI must use the actual native provider probe");
assert.ok(src.includes("await saveProfile(profile)"),
  "The wizard must save through the existing OS-keychain-protected profile path");
console.log("Cloud provider setup: S3/B2/R2/GCS/WebDAV/Nextcloud + unsafe endpoint guards passed");

assert.ok(src.includes('if (actionRef.current) return false;'));
for (const kind of ["test", "save", "browse"]) {
  assert.ok(src.includes('begin("' + kind + '")'), kind + " must acquire the common synchronous lock");
}
assert.ok(src.includes('finally { end(); }') || src.includes('finally {\n      end();'), "always release action lock");
assert.ok(src.includes("verifiedRef.current = false;"), "field changes invalidate old verification");
assert.ok(src.includes("if (verifiedRef.current) toast.success"), "save must use current verification state");
assert.ok(src.includes("onClose: closeIfIdle"), "Escape must respect native picker and IPC");

const states = [];
const refs = [];
let si = 0, ri = 0;
let escape, probeCalls = 0, saveCalls = 0, pickerCalls = 0, closed = 0, backed = 0;
let probeResult, saveResult, pickerResult;
const notices = [];
const deferred = () => {
  let resolve, reject;
  const promise = new Promise((ok, fail) => { resolve = ok; reject = fail; });
  return { promise, resolve, reject };
};
const react = {
  useState(initial) {
    const index = si++;
    if (!(index in states)) states[index] = initial;
    return [states[index], (value) => {
      states[index] = typeof value === "function" ? value(states[index]) : value;
    }];
  },
  useRef(initial) {
    const index = ri++;
    return refs[index] ?? (refs[index] = { current: initial });
  },
};
const jsx = (type, props) => ({ type, props });
const componentRuntime = { exports: {} };
const modules = {
  react,
  "react/jsx-runtime": { jsx, jsxs: jsx, Fragment: "fragment" },
  "@tauri-apps/plugin-dialog": { open: () => { pickerCalls++; return pickerResult.promise; } },
  "@/stores/connectionsStore": {
    useConnections: (selector) => selector({
      saveProfile: () => { saveCalls++; return saveResult.promise; },
    }),
  },
  "@/hooks/useDialog": { useDialog: (_, options) => { escape = options.onClose; } },
  "@/stores/toastStore": { toast: {
    success: (...args) => notices.push(["success", ...args]),
    warning: (...args) => notices.push(["warning", ...args]),
  } },
  "@/lib/errors": { toastError: (_, message) => notices.push(["error", message]) },
  "@/lib/ipc": { ipc: { probeCloudStorage: () => { probeCalls++; return probeResult.promise; } } },
};
new Function("require", "exports", "module", compiled.outputText)(
  (name) => modules[name] ?? {}, componentRuntime.exports, componentRuntime,
);
const render = () => {
  si = 0; ri = 0;
  return componentRuntime.exports.CloudStorageConnect({
    onClose: () => { closed++; }, onBack: () => { backed++; }, onSaved: () => {},
  });
};
function nodes(value) {
  if (Array.isArray(value)) return value.flatMap(nodes);
  if (!value || typeof value !== "object" || !value.props) return [];
  return [value, ...nodes(value.props.children)];
}
function label(value) {
  if (Array.isArray(value)) return value.map(label).join("");
  if (value && typeof value === "object") return label(value.props?.children);
  return typeof value === "string" ? value : "";
}
function button(root, name) {
  const match = nodes(root).find((node) =>
    node.type === "button" && (node.props["aria-label"] === name || label(node.props.children).trim() === name)
  );
  assert.ok(match, "control exists: " + name);
  return match.props.onClick;
}
const flush = () => new Promise((resolve) => setImmediate(resolve));
let view = render();
// Populate the actual wizard inputs through their event callbacks.
const inputs = nodes(view).filter((node) => node.type === "input");
inputs.find((node) => node.props.placeholder === "your-bucket").props.onChange({ target: { value: "my-bucket" } });
inputs.find((node) => node.props.autoComplete === "off" && node.props.value === "" && !node.props.placeholder && !node.props.type).props.onChange({ target: { value: "TEST_KEY" } });
inputs.find((node) => node.props.type === "password").props.onChange({ target: { value: "TEST_SECRET_NOT_REAL" } });
view = render();
probeResult = deferred();
saveResult = deferred();
const testConnection = button(view, "Test Connection");
testConnection(); testConnection();
button(view, "Save Connection")();
button(view, "Cancel")(); escape();
button(view, "Back to account sign-in")();
assert.equal(probeCalls, 1, "same-render double click must not duplicate native probes");
assert.equal(saveCalls, 0, "cannot save while probe is outstanding");
assert.equal(closed, 0); assert.equal(backed, 0);
probeResult.reject(new Error("network unavailable"));
await flush();
assert.ok(notices.some((item) => item[0] === "error" && item[1] === "Cloud connection test failed"));
view = render();
probeResult = deferred();
button(view, "Test Connection")();
assert.equal(probeCalls, 2, "failed probe unlocks retry");
probeResult.resolve();
await flush();
view = render();
// A changed bucket must invalidate the successful read-only probe.
nodes(view).find((node) => node.props.placeholder === "your-bucket").props.onChange({ target: { value: "other-bucket" } });
view = render();
const saveConnection = button(view, "Save Connection");
saveConnection(); saveConnection();
assert.equal(saveCalls, 1, "same-render duplicate save suppressed");
assert.equal(closed, 0);
saveResult.reject(new Error("disk full"));
await flush();
assert.equal(closed, 0, "failed save keeps dialog open");
view = render();
saveResult = deferred();
button(view, "Save Connection")();
assert.equal(saveCalls, 2);
saveResult.resolve();
await flush();
assert.equal(closed, 1);
assert.ok(notices.some((item) => item[0] === "warning" && item[1] === "Saved without verification"));
// Fresh mount, GCS picker pending; attempt provider switch, close and duplicate browse.
states.length = 0; refs.length = 0;
view = render();
button(view, "Google Cloud Storage")();
view = render();
pickerResult = deferred();
const browse = button(view, "Browse");
browse(); browse(); button(view, "Cancel")(); escape();
button(view, "Amazon S3 / compatible")();
assert.equal(pickerCalls, 1);
assert.equal(closed, 1);
pickerResult.resolve("/protected/key.json");
await flush();
view = render();
assert.equal(nodes(view).find((node) => node.props["aria-label"] === "Selected service-account key").props.value, "/protected/key.json");
console.log("Cloud wizard callback failure, retry, duplicate action and picker isolation regressions passed.");
