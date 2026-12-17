#!/usr/bin/env bash
# Check both public platforms without using the operator's GHCR credentials.
set -euo pipefail
version=${1:?expected version without v}
revision=${2:?expected full release commit}
image="ghcr.io/david-hajnal/mushroom:$version"
config=$(mktemp -d)
trap 'rm -f "$config/config.json"; rmdir "$config" 2>/dev/null || true' EXIT
# Preserve the Docker Desktop endpoint when switching to an empty config.
export DOCKER_HOST="${DOCKER_HOST:-$(docker context inspect --format '{{.Endpoints.docker.Host}}')}"
unset DOCKER_CONTEXT
export DOCKER_CONFIG="$config"
# A nonempty auth map suppresses automatic discovery of system credential helpers.
printf '%s\n' '{"auths":{"unused.invalid":{}}}' > "$config/config.json"
# Classic Docker stores only the platform just pulled under this tag.
# Multi-platform stores need an explicit selection during inspection.
inspect_help=$(docker image inspect --help)
for arch in arm64 amd64; do
  docker pull --platform "linux/$arch" "$image"
  if [[ "$inspect_help" == *--platform* ]]; then
    docker image inspect --platform "linux/$arch" "$image"
  else
    docker image inspect "$image"
  fi |
    jq -e --arg arch "$arch" --arg version "$version" --arg rev "$revision" '
    .[0] | .Os == "linux" and .Architecture == $arch and
    (.Config.Labels | .["io.hass.type"] == "app" and
    .["io.hass.arch"] == (if $arch == "arm64" then "aarch64" else "amd64" end) and
    .["io.hass.version"] == $version and .["org.opencontainers.image.revision"] == $rev and
    .["org.opencontainers.image.version"] == $version)'
done
