#!/usr/bin/env bash
set -euo pipefail
dist=$1
tag=models-high-v1
title='Dueting · 오프라인 전사 모델 (정확도 우선) · v1'
api="repos/$GITHUB_REPOSITORY/releases"
test "$GITHUB_REPOSITORY" = "coille02/Dueting"
(cd "$dist" && sha256sum -c SHA256SUMS.txt)
test "$(find "$dist" -maxdepth 1 -type f | wc -l)" -eq 9

# Resume only our own draft on a rerun. Never replace a published release.
id=$(gh api "$api?per_page=100" | jq -r --arg tag "$tag" '
  .[] | select(.tag_name == $tag) |
  if .draft and .author.login == "github-actions[bot]" then .id
  else error("Release exists") end')
if [[ -z $id ]]; then
    id=$(gh api "$api" -X POST -f tag_name="$tag" -f target_commitish="$GITHUB_SHA" \
        -f name="$title" -F draft=true -F prerelease=true -f make_latest=false \
        -F body=@offline/README.md --jq '.id')
fi
[[ $id =~ ^[0-9]+$ ]]
for path in "$dist"/*; do
    name=$(basename "$path")
    [[ $name =~ ^[a-zA-Z0-9._-]+$ ]]
    digest="sha256:$(sha256sum "$path" | cut -d' ' -f1)"
    size=$(stat -c '%s' "$path")
    echo "Checking $name ($size bytes)"
    for try in 1 2 3; do
        if gh api "$api/$id/assets" | jq -e --arg name "$name" --arg hash "$digest" \
              --argjson size "$size" 'any(.[]; .name==$name and .state=="uploaded"
                 and .size==$size and .digest==$hash)' >/dev/null; then
            break
        fi
        echo "Uploading $name (attempt $try)"
        if curl -q -fsS --connect-timeout 30 --speed-time 120 --speed-limit 1024 \
            -H "Authorization: Bearer $GH_TOKEN" -H 'Content-Type: application/octet-stream' \
            -X POST --upload-file "$path" -o /dev/null \
            "https://uploads.github.com/$api/$id/assets?name=$name"; then
            break
        fi
        sleep 10
    done
done

# Require the exact file set and every server-side digest before making the release public.
remote=$(gh api "$api/$id/assets")
echo "$remote" | jq -e 'length==9 and all(.[]; .state=="uploaded")' >/dev/null
echo "$remote" | jq -r '.[] | [.digest,.name] | @tsv' | sort
diff -u <(cd "$dist" && sha256sum * | sort) \
    <(echo "$remote" | jq -r '.[] | (.digest | ltrimstr("sha256:"))+"  "+.name' | sort)
gh api "$api/$id" -X PATCH -F draft=false -F prerelease=true -f make_latest=false \
    -f target_commitish="$GITHUB_SHA" -F body=@offline/README.md --jq '.html_url'
gh api "$api/tags/$tag" | jq -e '.draft==false and (.assets|length)==9'
