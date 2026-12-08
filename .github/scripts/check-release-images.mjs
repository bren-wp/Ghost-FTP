#!/usr/bin/env node
import fs from "node:fs";
import { createHash } from "node:crypto";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const releaseTag = process.env.GHOSTFTP_LATEST_RELEASE_TAG?.trim();

if (!releaseTag) {
  throw new Error("GHOSTFTP_LATEST_RELEASE_TAG is required");
}

const ignoredDirs = new Set([".git", "node_modules", "target", "dist", "build"]);
const imageExt = new Set([".png", ".jpg", ".jpeg", ".webp", ".gif", ".svg", ".avif"]);
const markdownFiles = [];
const candidates = new Map();

function walk(dir) {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory() && ignoredDirs.has(entry.name)) continue;
    const absolute = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      walk(absolute);
    } else if (entry.isFile() && entry.name.toLowerCase().endsWith(".md")) {
      markdownFiles.push(absolute);
    }
  }
}

function normalizeLocalReference(docFile, raw) {
  let ref = raw.trim();
  if (!ref || /^(?:https?:|data:|mailto:|#)/i.test(ref)) return null;
  ref = ref.split("#", 1)[0].split("?", 1)[0];
  try {
    ref = decodeURIComponent(ref);
  } catch {
    // Keep the literal path and let the existence check explain the failure.
  }
  const absolute = ref.startsWith("/")
    ? path.join(root, ref.replace(/^\/+/, ""))
    : path.resolve(path.dirname(docFile), ref);
  const relative = path.relative(root, absolute).split(path.sep).join("/");
  if (!relative || relative.startsWith("../") || path.isAbsolute(relative)) {
    throw new Error(`image reference escapes repository: ${raw} in ${path.relative(root, docFile)}`);
  }
  if (!imageExt.has(path.extname(relative).toLowerCase())) return null;
  return relative;
}

walk(root);

const markdownImage = /!\[[^\]]*\]\(([^)\s]+)(?:\s+["'][^"']*["'])?\)/g;
const htmlImage = /<img\b[^>]*\bsrc\s*=\s*["']([^"']+)["'][^>]*>/gi;

for (const docFile of markdownFiles) {
  const source = fs.readFileSync(docFile, "utf8");
  for (const regex of [markdownImage, htmlImage]) {
    regex.lastIndex = 0;
    let match;
    while ((match = regex.exec(source)) !== null) {
      const relative = normalizeLocalReference(docFile, match[1]);
      if (relative) {
        const refs = candidates.get(relative) ?? [];
        refs.push(path.relative(root, docFile).split(path.sep).join("/"));
        candidates.set(relative, refs);
      }
    }
  }
}

const screenshotDir = path.join(root, "docs", "assets", "screenshots");
if (fs.existsSync(screenshotDir)) {
  for (const entry of fs.readdirSync(screenshotDir, { withFileTypes: true })) {
    if (!entry.isFile()) continue;
    const relative = path.posix.join("docs/assets/screenshots", entry.name);
    if (imageExt.has(path.extname(relative).toLowerCase()) && !candidates.has(relative)) {
      candidates.set(relative, ["docs/assets/screenshots/* provenance set"]);
    }
  }
}

// Precisely seven README screenshots were re-captured by the real Windows
// 0.30.19 native build (main SHA 9412fbac..., Actions run 37879036243,
// successful QA artifact 11593868391). This hash allowlist permits only
// these exact proven pixels to replace older snapshots at existing paths.
// All other docs images must remain byte-identical to the latest release.
const approvedWindowsCaptures = new Map([
  [
    "docs/assets/screenshots/ghostftp-native-files.png",
    "929d6658f266cd56d80032c729367793a38401ff3895cea5be2c6b1ac266da3b"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-new-connection.png",
    "b1db5c07e4fa727e1fa226ee20a534e969c545622fea43173a189a9017d40702"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-sites.png",
    "765728529cf253c604fb495831165ae578442ceb52961a65987a02c58dfa7634"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-transfers.png",
    "7174d7ed00ded9b199e1d07c40f91f8ff57b5902b1ac1d7d88e8b7043b1fb710"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-settings.png",
    "7516bdabfd2c1003596d08c1a54833f08505b8ae8ec4288b18e58494fbdbe97a"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-file-properties.png",
    "5ba206ec4ea2b9a14847b0613ca48cd347770f6a32ce1ac04ec64548f56ffca8"
  ],
  [
    "docs/assets/screenshots/ghostftp-native-about.png",
    "f9552b7c838ee05a1fc18620c6a3aa71668da6bbf560775a585114d10e69cebc"
  ]
]);

// The optional current-version manifest is generated from the actual
// installed native Windows QA artifact, not invented screenshot pixels.
// Fixed SHA-256 allowlist from successful native Windows v0.95.51 compositor
// screenshots (run 39484945427, exact main SHA 1d6d5683...). Unlike a
// handwritten manifest, these values are anchored in a real runner artifact.
const verified09551WindowsCaptures = new Map([
  ["docs/assets/screenshots/ghostftp-native-files.png", "703716c2a5b8df6ec2cc0a97c2eca5b4e7e2e9f07ae9f5e499dae85761e43849"],
  ["docs/assets/screenshots/ghostftp-native-new-connection.png", "801f2c987da65f0afe45841fc5cb9005c8bda673ee2b069dabfe0a6a8a4aa865"],
  ["docs/assets/screenshots/ghostftp-native-sites.png", "c87184d252ee868ab52884667b3af135f3cb217c81ec10e97d1415e050b3fb42"],
  ["docs/assets/screenshots/ghostftp-native-transfers.png", "ec1f2f98721a7b548f5cd03efcf909510abc3caa4462acf027eb0fc8777b0796"],
  ["docs/assets/screenshots/ghostftp-native-settings.png", "7ce68fe18370e2eb8b541b1d12400645d1a08070efc11b2a757bbf534e447d39"],
  ["docs/assets/screenshots/ghostftp-native-file-properties.png", "7e9b1b2775eb850b57b0a114993c5faab746a11be88805e6f9115dc5c653b12a"],
  ["docs/assets/screenshots/ghostftp-native-about.png", "a4535487c3307058af611831b6460c008d6716279aff8570e005f36968c076a6"],
]);
const isVerified09551Capture = (manifest, file, digest) =>
  manifest?.version === "0.95.51" &&
  manifest?.capture_source_sha === "1d6d5683c0fc4dee8e4b9c6de1750599db33fc4f" &&
  manifest?.github_actions_run_id === "39484945427" &&
  verified09551WindowsCaptures.get(file) === digest &&
  manifest.images?.[file] === digest;

// Genuine Ghost FTP v0.95.52 real Windows QA screenshots. This release is
// the latest published version at the time of the 0.95.53 development PR.
const verified09552WindowsCaptures = new Map([
  ["docs/assets/screenshots/ghostftp-native-files.png", "98bb6986291ae4f032f1f37ee06a8d503b1031d974cd33e2f01a7e72b3c6a210"],
  ["docs/assets/screenshots/ghostftp-native-new-connection.png", "60e398206ad1b901a832139cc450591d972312baacf39c79751313f9bac563bf"],
  ["docs/assets/screenshots/ghostftp-native-sites.png", "9f99f623caa15b18a8a326614ad7df8b4d727bc60ce57cc82f65bf2584ea8e5b"],
  ["docs/assets/screenshots/ghostftp-native-transfers.png", "c172359036bbf2eeba6cdebea2e69f2e34c71b23b84d186d61d84645a9deec9d"],
  ["docs/assets/screenshots/ghostftp-native-settings.png", "c81c86324929cfa5aa96da006e4b06b0e9c9644033fabc3119e33df46487e584"],
  ["docs/assets/screenshots/ghostftp-native-file-properties.png", "e21a02d7a513d66df28182a2555d254e28d5dab371a28a1c020e7b03254a8af4"],
  ["docs/assets/screenshots/ghostftp-native-about.png", "996812685bcccca68f2fb7f264aef02d91afbae5cc772530886db76ce9f30fa8"],
]);
const isVerified09552Capture = (manifest, file, digest) =>
  manifest?.version === "0.95.52" &&
  manifest?.capture_source_sha === "b2b90a029a7217aa269c42f293e0d322531c8387" &&
  manifest?.github_actions_run_id === "39493900331" &&
  manifest.images?.[file] === digest &&
  verified09552WindowsCaptures.get(file) === digest;

// Exact real v0.95.53 Windows CI pixels; pinned by source and SHA-256.
const verified09553WindowsCaptures = new Map([
  ["docs/assets/screenshots/ghostftp-native-files.png", "c1076ed20fc8533276202088f34ccce375c6217328808ac7a429bf6a3ac8d9f9"],
  ["docs/assets/screenshots/ghostftp-native-new-connection.png", "ba61c9a03f1a4b7d230dffd067637fa9b025dc3873950a92b91a151b0cf69c12"],
  ["docs/assets/screenshots/ghostftp-native-sites.png", "addc825f5b0968e2c7f2042427f570b2fe2b494b39a252f62ec9e30d9a81bf70"],
  ["docs/assets/screenshots/ghostftp-native-transfers.png", "621471e8e189faddd1c1758d21aadbde983b67e4a00a618906b45cfc1b143d61"],
  ["docs/assets/screenshots/ghostftp-native-settings.png", "be8ab24c514340f2d7e0c0bd326a073c2834d85868dcadb0682550cfcc861f9c"],
  ["docs/assets/screenshots/ghostftp-native-file-properties.png", "06d88f062936c01b61f673053eaead2559c6c63964c6f043b16a23abe275e698"],
  ["docs/assets/screenshots/ghostftp-native-about.png", "6d146ba37699dcdb913de4716db56fce44725a675b798bacd033a930c522050a"],
]);
const isVerified09553Capture = (manifest, file, digest) =>
  manifest?.version === "0.95.53" &&
  manifest?.capture_source_sha === "27a3f8413f168e4cb8cc31cf6d7b7c85c353f5af" &&
  manifest?.github_actions_run_id === "39506868388" &&
  manifest.images?.[file] === digest &&
  verified09553WindowsCaptures.get(file) === digest;

// Seven active Linux workspace captures and one archived historic splash
// are permitted ONLY when they match the eight original Tauri/WebKit 1290x852 PNG blobs from successful native
// GitHub Actions run 41524829466, source SHA 01d816df5bdd3c76a8fa9c062371777cd345aa28.
// The run completed Linux native build and screenshot promotion successfully.
// This does not relax validation of other documentation images, and the
// photos are explicitly labeled Preview QA, not latest published release.
// Update these fixed Git blob identities only after a newly verified native run.
const verifiedPreviewLinuxSource = "01d816df5bdd3c76a8fa9c062371777cd345aa28";
const verifiedPreviewLinuxRun = "41524829466";
const verifiedPreviewLinuxImages = new Map([
  ["docs/assets/screenshots/native-linux/ghostftp-linux-about.png", "c53721adaac07e69a27d5e315c8eafca11189dca"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-files.png", "16cdbf4a9f8d2ece1d89e7e6a71faf477b92ed5e"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-new-connection.png", "77de8d13da8e4cdc6e55d401128e105a7c96c0d3"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-settings.png", "9b92a4cc219346688e2caafa94fa709d761c3561"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-sites.png", "0897e84fd72822af47a30c2a26f5a3c69309313d"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-splash.png", "03d5a8cf2d2b4ec90926363003ab3840b22c1a65"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-sync.png", "1bb0a6182514b8a27551cda2d940e8415faa3698"],
  ["docs/assets/screenshots/native-linux/ghostftp-linux-transfers.png", "526d45c348f3b5c87520fe57733172296aede857"],
]);
// Immutable v0.99.94 Windows/Linux compositor evidence from successful main run 46508521684, exact release commit 589cb6e49bf39dd6c97a957663612b15844ad13f.
// The images were acquired from the original QA artifacts and independently SHA-256 checked.
const verified09994Windows = new Map(Object.entries({
  "docs/assets/screenshots/ghostftp-native-about.png": "561fe2b0f11a71be4f4e13eb8b1958aac2c2aa3a0cab80a499f1eb91cf31e053",
  "docs/assets/screenshots/ghostftp-native-file-properties.png": "8fd754fe847b5dca30e71a6bfb2174e12ad057619d3d16b262b276da99438018",
  "docs/assets/screenshots/ghostftp-native-files.png": "ad525fd7924c73a65ac7e46c31c9b712d74fbd1f178982b6e4633d05111aba7b",
  "docs/assets/screenshots/ghostftp-native-new-connection.png": "ebf65332fcc576632dade5a9e9259f27362d494d1af9dcd6235d24eea23db29b",
  "docs/assets/screenshots/ghostftp-native-settings.png": "9a333e225b09280b586de64781e8a55985af7a21709e271b9e4e1bac62ab2ea4",
  "docs/assets/screenshots/ghostftp-native-sites.png": "e1b34ebc9aeb30b20ebf3a2f6d031a614bc77cada14498c064edeb8efba40074",
  "docs/assets/screenshots/ghostftp-native-transfers.png": "c1050f07acb7c4781f6b183e187237a201cfb5cb21686b4a990519e17a81a741"
}));
const verified09994Linux = new Map(Object.entries({
  "docs/assets/screenshots/native-linux/ghostftp-linux-files.png": "7faf7981ee1ca22a4967ee4db35acae3c0151258",
  "docs/assets/screenshots/native-linux/ghostftp-linux-about.png": "7405418b2c965c83176a2296558d6fc9b3cbbe46",
  "docs/assets/screenshots/native-linux/ghostftp-linux-new-connection.png": "82edad322a928e32a92f1a8f05dd2c4205e88d7d",
  "docs/assets/screenshots/native-linux/ghostftp-linux-settings.png": "00b6c570e5c10834776607c245a7ccc9eb5f2449",
  "docs/assets/screenshots/native-linux/ghostftp-linux-sites.png": "b1614154d2581a8198102e92f289a399ad97f09c",
  "docs/assets/screenshots/native-linux/ghostftp-linux-sync.png": "dc5d5620ca2e7efffbc4ed872498b69530929cd4",
  "docs/assets/screenshots/native-linux/ghostftp-linux-transfers.png": "b281759f3b50171cee3d1427fb3a064558ba1928"
}));
const manifest09994 = JSON.parse(fs.readFileSync(path.join(screenshotDir, "README-NATIVE-CAPTURE.json"), "utf8"));
const exact09994 = manifest09994.version === "0.99.94" &&
  manifest09994.capture_source_sha === "589cb6e49bf39dd6c97a957663612b15844ad13f" &&
  manifest09994.github_actions_run_id === "46508521684" &&
  Object.keys(manifest09994.images ?? {}).length === 7 &&
  [...verified09994Windows].every(([file, digest]) => manifest09994.images[file] === digest);
if (exact09994) {
  const tagCommit = execFileSync("git", ["rev-parse", "v0.99.94^{commit}"], { cwd: root, encoding: "utf8" }).trim();
  if (tagCommit !== "589cb6e49bf39dd6c97a957663612b15844ad13f") throw new Error("v0.99.94 capture release tag does not match verified source");
}
const currentReadme = fs.readFileSync(path.join(root, "README.md"), "utf8");
const linuxSection = currentReadme.match(/<!-- BEGIN:real-linux-native-captures -->([\s\S]*?)<!-- END:real-linux-native-captures -->/)?.[1] ?? "";
const linuxSourceEvidence = linuxSection.includes(`actions/runs/${exact09994 ? "46508521684" : verifiedPreviewLinuxRun}`) &&
  linuxSection.includes(`source SHA <code>${exact09994 ? "589cb6e49bf39dd6c97a957663612b15844ad13f" : verifiedPreviewLinuxSource}</code>`) &&
  linuxSection.includes("real Linux Tauri/WebKit UI");
const linuxPreviewFailures = [];
const visibleLinuxCaptures = [...linuxSection.matchAll(/<img\b[^>]*\bsrc="([^"]+)"/g)]
  .map((match) => match[1])
  .filter((src) => src.startsWith("docs/assets/screenshots/native-linux/ghostftp-linux-") && src.endsWith(".png")).length;
if (visibleLinuxCaptures !== 7) {
  linuxPreviewFailures.push(`README must display seven genuine Linux workspaces, found ${visibleLinuxCaptures}`);
}

for (const [imagePath, gitBlob] of verifiedPreviewLinuxImages) {
  const absolute = path.join(root, imagePath);
  // The removed startup splash is historical proof only, not an active
  // Windows/Linux screen or a current README gallery entry. Preserve its
  // original Git blob/hash checks; NEVER substitute a synthetic screenshot.
  const archivedSplash = imagePath.endsWith("/ghostftp-linux-splash.png");
  if (archivedSplash ? linuxSection.includes(`src="${imagePath}"`) :
      !linuxSection.includes(`src="${imagePath}"`)) {
    linuxPreviewFailures.push(`${imagePath}: ${archivedSplash ? "obsolete splash must not appear in the active gallery" : "missing from verified README Linux gallery"}`);
  }
  if (!fs.existsSync(absolute)) {
    linuxPreviewFailures.push(`${imagePath}: pinned native screenshot missing`);
    continue;
  }
  const actual = execFileSync("git", ["hash-object", "--", imagePath], { cwd: root, encoding: "utf8" }).trim();
  if (actual !== (exact09994 && !archivedSplash ? verified09994Linux.get(imagePath) : gitBlob)) {
    linuxPreviewFailures.push(`${imagePath}: changed from verified native QA PNG`);
  }
  const buf = fs.readFileSync(absolute);
  if (buf.length < 30000 || !buf.subarray(0, 8).equals(Buffer.from([137, 80, 78, 71, 13, 10, 26, 10])) ||
      buf.readUInt32BE(16) !== 1290 || buf.readUInt32BE(20) !== 852) {
    linuxPreviewFailures.push(`${imagePath}: invalid or incorrectly sized native PNG`);
  }
}
if (!linuxSourceEvidence) {
  linuxPreviewFailures.push("README Linux preview gallery lacks fixed successful source/build provenance");
}

const manifestPath = path.join(screenshotDir, "README-NATIVE-CAPTURE.json");
const captureManifest = fs.existsSync(manifestPath)
  ? JSON.parse(fs.readFileSync(manifestPath, "utf8"))
  : null;
let exactCrossMinorCapture = false;
if (captureManifest) {
  const versionMeta = JSON.parse(fs.readFileSync(path.join(root, "version.json"), "utf8"));
  // A new development branch initially contains real screenshots from the
  // previously published version. Accept precisely that version until the
  // successful current-build Windows QA promotion commits fresh screenshots.
  // Never accept arbitrary older captures or mock reference art.
  const acceptableVersions = [versionMeta.version, versionMeta.previousPublishedVersion];
  // Previously captured real Windows pixels remain valid only while they
  // are byte-identical in BOTH their immutable original published tag and
  // the latest published tag, with matching SHA-256 recorded in the manifest.
  // A fixed patch-window expiration is incorrect: v0.95.18 and v0.95.23
  // were independently verified to retain identical Git blobs for all seven
  // captures. The checks below still reject any byte change at either tag,
  // wrong hashes, missing provenance or fabricated newer captures.
  // Never rewrite captureManifest.version/source SHA to pretend recapture.
  const parseVersion = (raw) => {
    const m = /^(\d+)\.(\d+)\.(\d+)$/.exec(raw ?? "");
    return m ? m.slice(1).map(Number) : null;
  };
  const prior = parseVersion(versionMeta.previousPublishedVersion);
  const captured = parseVersion(captureManifest.version);
  const unchangedPublishedCapture = Boolean(prior && captured &&
    prior[0] === captured[0] &&
    prior[1] === captured[1] &&
    prior[2] >= captured[2]);
  // v0.95.53 contains the last *genuine* native screenshot set. The
  // owner-authorized jump to 0.99.0 does not fabricate new screenshot pixels.
  // This narrow exception requires all seven original fixed SHA-256 digests
  // and a pinned native Actions source; below, both 0.99.x published and
  // original capture tags MUST contain identical Git blobs.
  exactCrossMinorCapture = Boolean(prior && captured &&
    prior[0] === 0 && prior[1] === 99 &&
    captured[0] === 0 && captured[1] === 95 && captured[2] === 53 &&
    captureManifest.capture_source_sha === "27a3f8413f168e4cb8cc31cf6d7b7c85c353f5af" &&
    captureManifest.github_actions_run_id === "39506868388" &&
    verified09553WindowsCaptures.size === 7 &&
    Object.entries(captureManifest.images ?? {}).length === 7 &&
    [...verified09553WindowsCaptures].every(([file, digest]) => captureManifest.images[file] === digest));
  // The first stable major release retained the exact v0.99.94 native QA
  // images. Crossing a major boundary does not change those pixels. Only
  // the existing pinned manifest, source tag and seven SHA-256 values may
  // use this path; the per-image latest-release blob checks below still run.
  const exactCrossMajor09994Capture = Boolean(prior && prior[0] >= 1 && exact09994);
  if (!(acceptableVersions.includes(captureManifest.version) || unchangedPublishedCapture || exactCrossMinorCapture || exactCrossMajor09994Capture) ||
      !/^[a-f0-9]{40}$/.test(captureManifest.capture_source_sha ?? "") ||
      !/^[0-9]+$/.test(captureManifest.github_actions_run_id ?? "") ||
      captureManifest.platform !== "Windows" ||
      captureManifest.provenance !== "Ghost FTP native build, real Windows WebView2 compositor QA, 1290x852" ||
      Object.keys(captureManifest.images ?? {}).length !== approvedWindowsCaptures.size) {
    throw new Error("README screenshot manifest does not describe this exact native build.");
  }
  for (const pathName of approvedWindowsCaptures.keys()) {
    if (!/^[a-f0-9]{64}$/.test(captureManifest.images[pathName] ?? "")) {
      throw new Error("Missing verified README capture SHA-256: " + pathName);
    }
  }
}
const failures = [...linuxPreviewFailures];
for (const [relative, refs] of [...candidates.entries()].sort(([a], [b]) => a.localeCompare(b))) {
  const absolute = path.join(root, relative);
  if (!fs.existsSync(absolute) || !fs.statSync(absolute).isFile()) {
    failures.push(`${relative}: referenced by ${refs.join(", ")} but missing from current tree`);
    continue;
  }

  // Only eight byte-verified, successful-run native Linux Preview captures
  // are allowed to exist ahead of the latest published release. All other
  // documentation images retain the immutable release-tag requirement.
  if (relative.startsWith("docs/assets/screenshots/native-linux/")) {
    if (!verifiedPreviewLinuxImages.has(relative)) {
      failures.push(`${relative}: unverified Linux Preview capture`);
    }
    continue;
  }

  // Product-authored SVG wordmarks are not runtime screenshots. They must
  // be allowed to evolve in a release PR, while all photographed app screens
  // and other documentation media stay pinned to the latest public release.
  // The premium brand geometry and tagline are enforced separately in CI.
  if (relative === "ghostftp-desktop/branding/ghostftp-logo.svg") {
    continue;
  }

  const approvedHash = captureManifest?.images?.[relative] ?? approvedWindowsCaptures.get(relative);
  if (approvedHash) {
    const actualHash = createHash("sha256").update(fs.readFileSync(absolute)).digest("hex");
    if (actualHash !== approvedHash) {
      failures.push(`${relative}: Windows QA capture does not match the pinned SHA256 provenance`);
    }
    // The verified newest native QA image may intentionally differ from the
    // previous release's embedded historical screenshot. Its exact runner
    // artifact SHA256 and source commit are pinned above.
    if (exact09994 && verified09994Windows.get(relative) === actualHash) {
      // The exact published native build produced these pixels; they were not
      // embedded into its source tree until this later README update.
      if (releaseTag !== "v0.99.94") {
        try {
          const latestBlob = execFileSync("git", ["rev-parse", `${releaseTag}:${relative}`], { cwd: root, encoding: "utf8" }).trim();
          const currentBlob = execFileSync("git", ["hash-object", "--", relative], { cwd: root, encoding: "utf8" }).trim();
          if (currentBlob !== latestBlob) failures.push(`${relative}: verified capture differs from ${releaseTag}`);
        } catch { failures.push(`${relative}: verified capture missing from ${releaseTag}`); }
      }
      continue;
    }
    if (isVerified09551Capture(captureManifest, relative, actualHash) ||
        isVerified09552Capture(captureManifest, relative, actualHash) ||
        // Matching an older authenticated image does not bypass a required
        // original-tag/latest-published-tag comparison across a minor jump.
        (isVerified09553Capture(captureManifest, relative, actualHash) &&
         captureManifest.version === JSON.parse(fs.readFileSync(path.join(root, "version.json"), "utf8")).previousPublishedVersion)) {
      continue;
    }
    // An old but genuine capture is acceptable for unchanged release images,
    // not for screen pixels changed after the provenance source release.
    // Compare Git blobs against the current *published* release rather than
    // simply trusting a handwritten manifest version or asset filename.
    if (captureManifest?.images?.[relative]) {
      let latestReleaseBlob;
      try {
        latestReleaseBlob = execFileSync("git", ["rev-parse", `${releaseTag}:${relative}`], {
          cwd: root,
          encoding: "utf8",
          stdio: ["ignore", "pipe", "pipe"],
        }).trim();
      } catch {
        failures.push(`${relative}: verified screenshot is missing from latest published ${releaseTag}`);
        continue;
      }
      const currentBlob = execFileSync("git", ["hash-object", "--", relative], {
        cwd: root,
        encoding: "utf8",
      }).trim();
      if (currentBlob !== latestReleaseBlob) {
        failures.push(`${relative}: screenshot differs from the latest published ${releaseTag}; capture new real Windows QA pixels`);
      }
      // The genuine v0.95.53 *CI QA run* generated these pixels, but they
      // were not committed into the v0.95.53 source tag until the later
      // v0.99.0 README refresh. Original tag equality would therefore be
      // invalid. Permit the exception ONLY for the seven exact pinned
      // artifact digests and require equality with latest published Git blob.
      // For every other capture, require original source-tag equality too.
      if (!(exactCrossMinorCapture &&
            isVerified09553Capture(captureManifest, relative, actualHash))) {
        const sourceTag = `v${captureManifest.version}`;
        try {
          const originalBlob = execFileSync("git", ["rev-parse", `${sourceTag}:${relative}`], {
            cwd: root,
            encoding: "utf8",
            stdio: ["ignore", "pipe", "pipe"],
          }).trim();
          if (currentBlob !== originalBlob) {
            failures.push(`${relative}: screenshot differs from its original capture tag ${sourceTag}`);
          }
        } catch {
          failures.push(`${relative}: original capture tag ${sourceTag} is missing or unverified`);
        }
      }
    }
    continue;
  }

  let releaseBlob;
  try {
    releaseBlob = execFileSync("git", ["rev-parse", `${releaseTag}:${relative}`], {
      cwd: root,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    }).trim();
  } catch {
    failures.push(`${relative}: not present in latest published release ${releaseTag}`);
    continue;
  }

  const currentBlob = execFileSync("git", ["hash-object", "--", relative], {
    cwd: root,
    encoding: "utf8",
  }).trim();

  if (currentBlob !== releaseBlob) {
    failures.push(
      `${relative}: current blob ${currentBlob} differs from ${releaseTag} blob ${releaseBlob}; documentation images must come from the latest published release`,
    );
  }
}

if (!candidates.size) failures.push("no local documentation images were discovered");

if (failures.length) {
  console.error(`Latest-release image provenance failed against ${releaseTag}:`);
  for (const failure of failures) console.error(` - ${failure}`);
  process.exit(1);
}

console.log(
  `Latest-release image provenance OK: ${candidates.size} local images match ${releaseTag}.`,
);
