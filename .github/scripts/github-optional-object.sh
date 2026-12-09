#!/usr/bin/env bash
# Ghost FTP by Brendigo — optional GitHub API resource, fail closed.
# Accept the exact standalone diagnostic or a single matching JSON response.
is_not_found() {
  local diagnostic='gh: Not Found (HTTP 404)' body
  if [ "$1" = "$diagnostic" ]; then return 0; fi
  [[ "$1" == *"$diagnostic" ]] || return 1
  body="${1%"$diagnostic"}"
  jq -es 'length == 1 and (.[0] | type == "object" and .message == "Not Found" and (.status == "404" or .status == 404))' \
    <<< "$body" >/dev/null 2>&1
}

github_optional_object() {
  local response
  if response="$(gh api "$1" 2>&1)"; then
    jq -ces 'if length == 1 and (.[0] | type == "object" and (has("message") | not)) then .[0] else error("Unexpected GitHub resource response") end' <<< "$response"
    return
  fi
  if is_not_found "$response"; then
    printf 'null\n'
    return
  fi
  printf '%s\n' 'Unable to verify optional GitHub resource; refusing to infer absence.' >&2
  return 1
}
