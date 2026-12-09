#!/usr/bin/env bash
# Ghost FTP by Brendigo — optional GitHub API resource, fail closed.
github_optional_object() {
  local response diagnostic='gh: Not Found (HTTP 404)' body
  if response="$(gh api "$1" 2>&1)"; then
    jq -ces 'if length == 1 and (.[0] | type == "object" and (has("message") | not)) then .[0] else error("Unexpected GitHub resource response") end' <<< "$response"
    return
  fi
  if [ "$response" = "$diagnostic" ]; then
    printf 'null\n'
    return
  fi
  if [[ "$response" == *"$diagnostic" ]]; then
    body="${response%"$diagnostic"}"
    if jq -es 'length == 1 and (.[0] | type == "object" and .message == "Not Found" and (.status == "404" or .status == 404))' <<< "$body" >/dev/null 2>&1; then
      printf 'null\n'
      return
    fi
  fi
  printf '%s\n' 'Unable to verify optional GitHub resource; refusing to infer absence.' >&2
  return 1
}
