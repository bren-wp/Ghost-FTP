import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { evaluateNpmDevAudit } from "./check-npm-dev-audit-policy.mjs";

// Always call npm audit: advisory exceptions must never silence a failed query.
let raw = "";
try {
  raw = execFileSync("npm", ["audit", "--json"], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
} catch (error) {
  raw = error?.stdout?.toString?.() ?? "";
  if (!raw.trim()) throw error;
}
const audit = JSON.parse(raw);
const lock = JSON.parse(readFileSync(
  new URL("../../ghostftp-desktop/package-lock.json", import.meta.url), "utf8"
));

// Always verify all three locally patched parser copies, even when the
// vulnerability database returns no advisories for a withdrawn GHSA.
execFileSync(process.execPath, [
  fileURLToPath(new URL("../../ghostftp-desktop/scripts/patch-picomatch-redos.mjs", import.meta.url)),
  "--verify",
], { stdio: "inherit", timeout: 15000 });

const result = evaluateNpmDevAudit(audit, lock);
// Report every remaining advisory, including moderate/low ones that do not
// block the existing severity policy. Do not equate that policy with zero findings.
const findings = Object.entries(audit.vulnerabilities).map(([name, finding]) => ({
  package: name, severity: finding.severity,
  advisoryIds: (Array.isArray(finding.via) ? finding.via : [])
    .filter(via => via && typeof via === "object")
    .map(via => typeof via.source === "number" ? via.source : null)
    .filter(id => id !== null),
}));
console.log("npm audit remaining findings: " + JSON.stringify(findings));
if (result.affected.length === 0) {
  console.log("npm dev audit policy OK: no high/critical development vulnerabilities.");
} else {
  console.warn("Locally patched picomatch exception (GHSA-fc5q-39xc-vjpf): " +
    result.affected.join(", "));
  console.warn("The original npm tarball remains unmodified; runtime dependencies are audited separately.");
}
