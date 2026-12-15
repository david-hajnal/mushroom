#!/bin/sh
# Copy only the packaged source. Installation and rebuild are separate UI steps.
set -eu
cd "$(dirname "$0")/.."
case "${1:-install}" in
    install|update) action=${1:-install} ;;
    *) echo "Usage: sh deploy/copy-local-app.sh [install|update]" >&2; exit 2 ;;
esac
sh deploy/package-app.sh
ssh -T homeassistant "action=$action;"'
    set -eu
    command -v tar >/dev/null
    for root in /local_apps /addons; do
        if [ -d "$root" ] && [ -w "$root" ]; then
            cd "$root"
            break
        fi
    done
    case "$PWD" in
        /local_apps|/addons) ;;
        *) echo "No writable local apps mount. Use Terminal & SSH or Samba." >&2; exit 1 ;;
    esac
    app=magic_mirror
    if [ "$action" = install ] && [ -e "$app" ]; then
        echo "Existing App source. Back up before running update." >&2
        exit 1
    fi
    if [ "$action" = update ]; then
        test -f "$app/config.yaml"
        grep -qx "slug: magic_mirror" "$app/config.yaml"
    fi
    stage=$(mktemp -d .magic_mirror.XXXXXX)
    tar -xzf - -C "$stage"
    test -f "$stage/config.yaml"
    test -f "$stage/src/main.rs"
    if [ "$action" = update ]; then
        previous=".magic_mirror.previous.$(date +%s)"
        test ! -e "$previous"
        mv "$app" "$previous"
        echo "Previous source saved at $PWD/$previous"
    fi
    mv "$stage" "$app" || {
        if [ "$action" = update ]; then mv "$previous" "$app"; fi
        exit 1
    }
    echo "Copied source to $PWD/$app"
' < target/magic_mirror.tar.gz
