// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import ts from "typescript";
const raw = readFileSync(new URL("../packages/file-ui/src/lib/fileOperationPaths.ts", import.meta.url), "utf8");
const {outputText, diagnostics} = ts.transpileModule(raw, {
  compilerOptions: {module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022},
  reportDiagnostics: true,
});
assert.deepEqual(diagnostics ?? [], []);
const {siblingPath, childPath, parsePermissionMode, validLeafName} = await import(
  "data:text/javascript;base64," + Buffer.from(outputText).toString("base64")
);
test("relative POSIX renames remain relative, and root renames remain absolute", () => {
  assert.equal(siblingPath("old.txt", "new.txt"), "new.txt");
  assert.equal(siblingPath("./old.txt", "new.txt"), "./new.txt");
  assert.equal(siblingPath("/old.txt", "new.txt"), "/new.txt");
  assert.equal(siblingPath("folder/old.txt", "new.txt"), "folder/new.txt");
  assert.equal(siblingPath("a\\b/old", "new\\name"), "a\\b/new\\name");
});
test("Windows and UNC siblings preserve root and path separator", () => {
  assert.equal(siblingPath("C:\\old", "new"), "C:\\new");
  assert.equal(siblingPath("C:old", "new"), "C:new");
  assert.equal(siblingPath("C:/old", "new"), "C:/new");
  assert.equal(siblingPath("\\\\server\\share\\old", "new"), "\\\\server\\share\\new");
});
test("folder creation preserves path semantics", () => {
  assert.equal(childPath(".", "new"), "./new");
  assert.equal(childPath("", "new"), "new");
  assert.equal(childPath("/", "new"), "/new");
  assert.equal(childPath("C:\\", "new"), "C:\\new");
  assert.equal(childPath("C:", "new"), "C:new");
  assert.equal(childPath("\\\\server\\share", "new"), "\\\\server\\share\\new");
});
test("leaf input cannot be used to navigate or target another directory", () => {
  for (const name of ["", " ", ".", "..", "../other", "/absolute", "nested/name", "a\0b"]) {
    assert.equal(validLeafName(name, false), false);
    assert.throws(() => siblingPath("/old", name));
    assert.throws(() => childPath("/", name));
  }
  for (const name of ["..\\other", "D:other", "CON.txt", "NUL", "LPT1", "COM¹", "trail.", "trail ", "bad?"]) {
    assert.equal(validLeafName(name, true), false);
    assert.throws(() => childPath("C:\\", name));
  }
  assert.equal(validLeafName("a\\b", false), true);
  assert.equal(validLeafName("file name.txt", true), true);
});
test("chmod accepts only one to three complete octal digits, including zero", () => {
  for (const [value, expected] of [["0",0],["000",0],["7",7],["64",52],["644",420],["755",493],["777",511]]) {
    assert.equal(parsePermissionMode(value), expected);
  }
  for (const value of ["","755abc","78","888","0777","-1","+1"," 755","755 ","7.5","0o755","755\n"]) {
    assert.equal(parsePermissionMode(value), null, value);
  }
});
