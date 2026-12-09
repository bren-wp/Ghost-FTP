// Ghost FTP by Brendigo
import assert from "node:assert/strict";
import test from "node:test";
import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";
const script = fileURLToPath(new URL("./github-optional-object.sh", import.meta.url));
function query(body, diagnostic, exitCode) {
  return spawnSync("bash", ["-c", 'source "$1"; gh() { printf "%s" "$MOCK_BODY"; printf "%s" "$MOCK_DIAGNOSTIC" >&2; return "$MOCK_EXIT"; }; github_optional_object resource', "_", script], {
    encoding: "utf8", env: {...process.env, MOCK_BODY: body, MOCK_DIAGNOSTIC: diagnostic, MOCK_EXIT: String(exitCode)}
  });
}
test("only successful resource objects and confirmed 404s are accepted", () => {
  const notFound = "gh: Not Found (HTTP 404)";
  const good = query('{"object":{"sha":"abc"}}', "", 0);
  assert.equal(good.status, 0);
  assert.deepEqual(JSON.parse(good.stdout), {object:{sha:"abc"}});
  for (const [body, diagnostic] of [["", notFound], ['{"message":"Not Found","status":"404"}', notFound]]) {
    const absent = query(body, diagnostic, 1);
    assert.equal(absent.status, 0);
    assert.equal(absent.stdout.trim(), "null");
  }
  for (const [body, diagnostic, status] of [
    ["", "network timeout", 1],
    ['{"message":"Forbidden","status":"403"}', notFound, 1],
    ['{"message":"Not Found","status":"404"}', "", 1],
    ["", "", 0], ["null", "", 0], ['{"message":"Not Found","status":"404"}', "", 0],
    ['{}{}', "", 0], ["malformed", notFound, 1],
  ]) assert.notEqual(query(body, diagnostic, status).status, 0);
});
