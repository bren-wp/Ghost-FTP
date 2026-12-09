#!/usr/bin/env bash
# Repair only release metadata of fully verified source-pinned Preview editions.
# NEVER DELETE OR REWRITE releases, their artifacts, or their immutable tags.
set -euo pipefail
test "$GITHUB_REPOSITORY" = "bren-wp/Ghost-FTP"
test -n "$GH_TOKEN"
node .github/scripts/check-release-channel.mjs
CURRENT="$(node -p 'require("./version.json").version')"
MODE="$GHOSTFTP_METADATA_EVENT"
case "$MODE" in push|schedule|successful-release|release-edited|manual) ;; *) exit 1 ;; esac

# Explicitly known historical editions may have disappeared from public inventory.
# Only paired HTTP 404 responses are quarantined. No missing current/predecessor,
# inconsistent remote state or transport/permission error can use this exception.
is_not_found() {
  local diagnostic='gh: Not Found (HTTP 404)' body
  # gh api may emit its JSON response body on stdout immediately followed
  # by the diagnostic on stderr (without a separating newline).
  if [ "$1" = "$diagnostic" ]; then return 0; fi
  [[ "$1" == *"$diagnostic" ]] || return 1
  body="${1%"$diagnostic"}"
  # Accept exactly one genuine 404 response object; never hide a conflicting
  # status, authorization failure, malformed payload or unrelated output.
  jq -es 'length == 1 and (.[0] | type == "object" and .message == "Not Found" and (.status == "404" or .status == 404))' \
    <<< "$body" >/dev/null 2>&1
}

historical_available() {
  local tag="$1" tag_result release_result tag_missing=false release_missing=false
  if [ "$tag" = "v$CURRENT" ] || [ "$tag" = "v$(node -p 'require("./version.json").previousPublishedVersion')" ]; then
    echo "::error::Historical exception cannot apply to the current or predecessor release." >&2
    exit 1
  fi
  case "$tag" in
    v0.95.53|v0.99.0|v0.99.1|v0.99.20|v0.99.21|v0.99.24|v0.99.25|v0.99.37|v0.99.38|v0.99.41) ;;
    *) echo "::error::Unexpected historical exception candidate $tag" >&2; exit 1 ;;
  esac
  if ! tag_result="$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" 2>&1)"; then
    if is_not_found "$tag_result"; then tag_missing=true
    else printf '%s\n' "$tag_result" >&2; exit 1; fi
  fi
  if ! release_result="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" 2>&1)"; then
    if is_not_found "$release_result"; then release_missing=true
    else printf '%s\n' "$release_result" >&2; exit 1; fi
  fi
  if [ "$tag_missing" = true ] && [ "$release_missing" = true ]; then
    echo "::warning::Historical $tag unavailable (both tag and release returned HTTP 404); archived evidence retained, integrity not verified. No remote mutation."
    return 1
  fi
  if [ "$tag_missing" != "$release_missing" ]; then
    echo "::error::Historical $tag has inconsistent tag/release availability; manual provenance review required." >&2
    exit 1
  fi
  return 0
}

enforce_preview() {
  local version="$1" sha="$2" tag="v$1" release id name after expected_pre
  case "$version" in
    0.95.53|0.99.0|0.99.1|0.99.20|0.99.21|0.99.25)
      if ! historical_available "$tag"; then return 0; fi ;;
  esac
  expected_pre="$(node --input-type=module -e 'import {requiresStable} from "./.github/scripts/check-release-channel.mjs"; console.log(!requiresStable(process.argv[1]))' "$version")"
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
  [[ "$sha" =~ ^[a-f0-9]{40}$ ]]
  test "$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq '.object.sha')" = "$sha"
  release="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag")"
  test "$(jq -r '.draft' <<< "$release")" = false
  test "$(jq -r '.tag_name' <<< "$release")" = "$tag"
  test "$(jq -r '.target_commitish' <<< "$release")" = "$sha"
  # Resolve the shared version-specific contract, not a second list of
  # hard-coded counts. Fail on validator errors before inspecting metadata.
  local required_list
  local -a required_assets
  required_list="$(node .github/scripts/validate-release-assets.mjs "$version" --list-required)"
  test -n "$required_list"
  mapfile -t required_assets <<< "$required_list"
  if [[ "$required_list" == *"GhostFTP-macOS-v$version-Preview.zip"* ]]; then
    # Preserve the historical metadata-only contract and identity markers.
    test "${#required_assets[@]}" -eq 21
    test "$(jq -r '.assets | length' <<< "$release")" -ge 21
    for name in "GhostFTP-v$version-SHA256SUMS.txt" "GhostFTP-macOS-v$version-Preview.zip"; do
      test "$(jq -r --arg name "$name" '[.assets[].name | select(. == $name)] | length' <<< "$release")" -eq 1
    done
  else
    # Modern release repair already verifies the full checksum manifest in
    # repair_recent. Recheck each required filename against this fresh API read.
    test "$(jq -r '.assets | length' <<< "$release")" -ge "${#required_assets[@]}"
    for name in "${required_assets[@]}"; do
      test "$(jq -r --arg name "$name" '[.assets[].name | select(. == $name)] | length' <<< "$release")" -eq 1
    done
  fi
  test "$(jq '[.assets[] | select((.size > 0) and (.digest | type == "string") and (.digest | test("^sha256:[a-f0-9]{64}$")))] | length' <<< "$release")" -eq "$(jq '.assets | length' <<< "$release")"
  id="$(jq -r '.id' <<< "$release")"
  test "$id" -gt 0
  # Keep the public title plain while preserving the honest GitHub prerelease
  # classification. Historical release titles are immutable for audit.
  if [ "$expected_pre" = false ] || [ "$version" = "$CURRENT" ]; then
    name="Ghost FTP $version"
  else
    name="Ghost FTP $version Preview"
  fi
  if [ "$(jq -r '.prerelease' <<< "$release")" != "$expected_pre" ] || [ "$(jq -r '.name' <<< "$release")" != "$name" ]; then
    echo "::notice::Correcting verified $tag Preview metadata; preserving all assets and immutable tags."
    jq -n --arg name "$name" --argjson pre "$expected_pre" '{prerelease:$pre,make_latest:"false",name:$name}' |
      gh api --method PATCH "repos/$GITHUB_REPOSITORY/releases/$id" --input - >/dev/null
  fi
  for attempt in $(seq 1 12); do
    after="$(gh api "repos/$GITHUB_REPOSITORY/releases/$id")"
    if [ "$(jq -r '.prerelease' <<< "$after")" = "$expected_pre" ] &&
       [ "$(jq -r '.name' <<< "$after")" = "$name" ] &&
       [ "$(jq -r '.draft' <<< "$after")" = false ]; then
      test "$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq '.object.sha')" = "$sha"
      # Detect any unexpected artifact replacement, reordering or digest mutation.
      # Sorting by immutable asset id permits harmless API list-order changes only.
      test "$(jq -c '[.assets[] | {id,name,size,digest}] | sort_by(.id)' <<< "$after")" = \
           "$(jq -c '[.assets[] | {id,name,size,digest}] | sort_by(.id)' <<< "$release")"
      test "$(jq -r '.target_commitish' <<< "$after")" = "$sha"
      echo "Confirmed Preview classification and unchanged SHA-256 asset inventory for immutable $tag."
      return 0
    fi
    sleep 5
  done
  echo "::error::GitHub did not preserve Preview metadata for $tag." >&2
  exit 1
}

# Two immutable released developer previews were incorrectly marked stable.
enforce_preview "0.95.53" "27a3f8413f168e4cb8cc31cf6d7b7c85c353f5af"
enforce_preview "0.99.0" "900d76e6e3273058270a48affe2664f968910a1b"
# v0.99.1 was published with 21 verified artifacts but incorrectly marked stable.
# The exact immutable tag and target commit must match before PATCHing metadata.
enforce_preview "0.99.1" "eb2e1899f0bb953b731e7b41e0109ba4decb324a"
# The latest unsigned Client Preview releases were also misclassified stable.
# Repair metadata only; preserve tag SHA and every original asset digest.
enforce_preview "0.99.20" "567c324213e20f1b87a4b6444a65b8150f747966"
enforce_preview "0.99.21" "8b68b7bb7ae2a1ac35779ac4f7f965597fcc114d"
# v0.99.24 has a live inventory of only 13 release assets; the original
# manifest required >=21. Those 13 assets are OBSERVED after the incident,
# not an attestation that the missing assets were never published. Fail if
# even this observed subset changes. Never patch incomplete release metadata,
# invent digests, silently upload replacements, or remove the immutable tag.
audit_incomplete_v09924() {
  local tag="v0.99.24" sha="f36026188b3defedb9464ad04e4c234afb8a399b"
  local release expected actual observed
  if ! historical_available "$tag"; then return 0; fi
  test "$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq '.object.sha')" = "$sha"
  release="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag")"
  test "$(jq -r '.draft' <<< "$release")" = false
  test "$(jq -r '.tag_name' <<< "$release")" = "$tag"
  test "$(jq -r '.target_commitish' <<< "$release")" = "$sha"
  expected="$(jq -c 'sort_by(.id)' .github/scripts/v0.99.24-observed-assets.json)"
  actual="$(jq -c '[.assets[] | {id,name,size,digest}] | sort_by(.id)' <<< "$release")"
  test "$(jq 'length' .github/scripts/v0.99.24-observed-assets.json)" -eq 13
  if [ "$actual" != "$expected" ]; then
    echo "::error::Quarantined $tag asset inventory changed; manual provenance review required." >&2
    exit 1
  fi
  echo "::warning::Historical $tag remains INCOMPLETE (13 observed assets, at least 21 required). Existing IDs, sizes and SHA-256 digests match the incident snapshot. Metadata was not modified; restore only from authenticated original evidence."
}

audit_incomplete_v09924
# v0.99.25 contains all 25 source-pinned assets but was observed with
# stable GitHub metadata. Reclassify only after the normal immutable gates.
enforce_preview "0.99.25" "2e00a640c65dcd4d73c0401071703c9312eb7881"

# Recent desktop releases have one exact package contract, unlike legacy tags.
# Re-check their immutable source and the FULL downloadable SHA256SUMS before
# repairing GitHub's editable prerelease/name fields. Never touch body or assets.
PREVIOUS="$(node -p 'require("./version.json").previousPublishedVersion')"

repair_recent() {
  local version="$1" pinned_sha="${2:-}" tag="v$1"
  local release sha source_version tmp checksum
  if [ "$version" != "$PREVIOUS" ] && [ "$version" != "$CURRENT" ]; then
    case "$version" in
      0.99.37|0.99.38) if ! historical_available "$tag"; then return 0; fi ;;
    esac
  fi
  # Before publication only the current release may be absent, and only on
  # an explicit HTTP 404. Other failures and missing predecessors stay fatal.
  if ! release="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag" 2>&1)"; then
    if [ "$version" = "$CURRENT" ] && [ "$MODE" != "successful-release" ] && is_not_found "$release"; then
      echo "::notice::$tag not yet publicly visible; release workflow is responsible for publishing it."
      return 0
    fi
    printf '%s\n' "$release" >&2
    exit 1
  fi
  sha="$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq '.object.sha')"
  [[ "$sha" =~ ^[a-f0-9]{40}$ ]] || { echo "::error::Non-commit tag for $tag" >&2; exit 1; }
  if [ -n "$pinned_sha" ] && [ "$sha" != "$pinned_sha" ]; then
    echo "::error::Source SHA for $tag drifted from expected $pinned_sha." >&2
    exit 1
  fi
  test "$(jq -r '.target_commitish' <<< "$release")" = "$sha" || {
    echo "::error::Release $tag target SHA disagrees with the immutable tag." >&2
    exit 1
  }
  source_version="$(gh api "repos/$GITHUB_REPOSITORY/contents/version.json?ref=$tag" --jq '.content' |
    base64 --decode | node -p 'JSON.parse(require("fs").readFileSync(0,"utf8")).version')"
  test "$source_version" = "$version" || {
    echo "::error::Tag $tag does not contain matching version.json." >&2
    exit 1
  }
  checksum="GhostFTP-v${version}-SHA256SUMS.txt"
  tmp="$(mktemp -d)"
  printf '%s\n' "$release" > "$tmp/release.json"
  gh release download "$tag" --pattern "$checksum" --dir "$tmp" >/dev/null
  test -s "$tmp/$checksum" || { echo "::error::Missing released checksums for $tag" >&2; exit 1; }
  # Metadata repair may read prerelease:false to FIX it. This is NOT the
  # normal post-publication gate, which still rejects prerelease:false.
  node .github/scripts/validate-release-assets.mjs "$version" \
    --metadata-repair-json "$tmp/release.json" --checksums "$tmp/$checksum"
  rm -rf "$tmp"
  enforce_preview "$version" "$sha"
}

if [ "$MODE" = successful-release ]; then
  SOURCE_SHA="$GHOSTFTP_PUBLISHED_SOURCE_SHA"
  test "$(git rev-parse HEAD)" = "$SOURCE_SHA"
fi

# Restore the ORIGINAL published filename of one known v0.99.41 asset.
# On 10 Nov 2026 its public GitHub release metadata was edited after successful
# publication: asset ID 729952759 was renamed from the checksum-manifest name
# to a non-Preview name, and the release was marked stable. This is a
# single-incident, fail-closed metadata-only correction. Never rewrite bytes.
repair_v09941_asset_name() {
  local tag="v0.99.41"
  local source_sha="0e420f35683ca8f85285e50bbbfb0286562ff5cd"
  local asset_id="729952759"
  local old_name="GhostFTP-macOS-v0.99.41.zip"
  local expected_name="GhostFTP-macOS-v0.99.41-Preview.zip"
  local expected_digest="sha256:201600cd6de99ac805f848a3ccdb951edcd84a4a3e2299fb2542e6d8d9fa254c"
  local checksum="GhostFTP-v0.99.41-SHA256SUMS.txt"
  local checksum_digest="0bc07fa0acb79f427dab8bb075ad19d5561046416c5ab1ea787cd7bc5c264cda"
  local release normalized tmp patched current
  if ! historical_available "$tag"; then return 0; fi
  release="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag")"
  if jq -e --arg name "$expected_name" '[.assets[] | select(.name == $name)] | length == 1' <<< "$release" >/dev/null; then
    return 0
  fi
  test "$(jq -r '.target_commitish' <<< "$release")" = "$source_sha" || {
    echo "::error::v0.99.41 source changed; asset recovery forbidden." >&2; exit 1;
  }
  test "$(gh api "repos/$GITHUB_REPOSITORY/git/ref/tags/$tag" --jq '.object.sha')" = "$source_sha" || {
    echo "::error::v0.99.41 immutable tag changed; asset recovery forbidden." >&2; exit 1;
  }
  test "$(jq -r '.draft' <<< "$release")" = false
  test "$(jq -r '.assets | length' <<< "$release")" = 21
  test "$(jq -r --argjson id "$asset_id" --arg name "$old_name" --arg digest "$expected_digest" \
    '[.assets[] | select(.id == $id and .name == $name and .digest == $digest and .size == 1250624 and .state == "uploaded")] | length' <<< "$release")" = 1 || {
    echo "::error::v0.99.41 asset identity, size or hash changed; manual provenance review required." >&2; exit 1;
  }
  tmp="$(mktemp -d)"
  gh release download "$tag" --pattern "$checksum" --dir "$tmp" >/dev/null
  test "$(sha256sum "$tmp/$checksum" | awk '{print $1}')" = "$checksum_digest" || {
    echo "::error::v0.99.41 original published SHA256SUMS changed; manual review required." >&2; exit 1;
  }
  # Verify the ENTIRE original checksum manifest by temporarily normalizing
  # ONLY the erroneous API asset label, leaving all IDs, sizes and hashes intact.
  jq --argjson id "$asset_id" --arg name "$expected_name" \
    '.assets |= map(if .id == $id then .name = $name else . end)' \
    <<< "$release" > "$tmp/normalized.json"
  node .github/scripts/validate-release-assets.mjs 0.99.41 \
    --metadata-repair-json "$tmp/normalized.json" --checksums "$tmp/$checksum"
  patched="$(gh api --method PATCH "repos/$GITHUB_REPOSITORY/releases/assets/$asset_id" -f name="$expected_name")"
  test "$(jq -r '.id' <<< "$patched")" = "$asset_id"
  test "$(jq -r '.name' <<< "$patched")" = "$expected_name"
  test "$(jq -r '.digest' <<< "$patched")" = "$expected_digest"
  test "$(jq -r '.size' <<< "$patched")" = 1250624
  current="$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$tag")"
  test "$(jq -c '[.assets[] | {id,name,size,digest}] | sort_by(.id)' <<< "$current")" = \
       "$(jq -c '[.assets[] | {id,name,size,digest}] | sort_by(.id)' "$tmp/normalized.json")" || {
    echo "::error::v0.99.41 asset inventory changed during filename restoration." >&2; exit 1;
  }
  rm -rf "$tmp"
  echo "::notice::Restored verified original v0.99.41 asset filename without changing its bytes, ID, size or SHA-256."
}

repair_v09941_asset_name

# Repair past misclassified 21-asset desktop releases as well as the moving
# predecessor/current pair. On main push the current version may not yet
# exist; on successful-release it MUST exist and match the source SHA.
declare -A SEEN_RECENT
for recent in "0.99.37" "0.99.38" "$PREVIOUS" "$CURRENT"; do
  if [ -n "${SEEN_RECENT[$recent]:-}" ]; then continue; fi
  SEEN_RECENT[$recent]=1
  if [ "$MODE" = successful-release ] && [ "$recent" = "$CURRENT" ]; then
    repair_recent "$recent" "$SOURCE_SHA"
  else
    repair_recent "$recent"
  fi
done
