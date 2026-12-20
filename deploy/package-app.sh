#!/bin/sh
# Source-only fallback. Production uses the prebuilt image from the Git store.
set -eu
cd "$(dirname "$0")/.."
export COPYFILE_DISABLE=1
mkdir -p target
stage=$(mktemp -d)
trap 'rm -f "$stage/config.yaml"; rmdir "$stage"' EXIT
sed '/^image:/d' magic_mirror/config.yaml > "$stage/config.yaml"
root=$PWD
tar -czf target/magic_mirror.tar.gz \
    Dockerfile .dockerignore Cargo.toml Cargo.lock src/*.rs static/index.html \
    static/assets/app.js static/assets/pixel-art.js static/assets/christmas.js static/assets/style.css static/assets/icons/*.svg \
    static/assets/fonts/*.woff2 deploy/app-entrypoint.sh \
    -C "$root/magic_mirror" README.md DOCS.md CHANGELOG.md \
    -C "$stage" config.yaml
echo "Created target/magic_mirror.tar.gz"
