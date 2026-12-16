#!/bin/sh
set -eu
umask 077
# Supervisor resolves !secret references at runtime. Keep Rust credentials env-only.
if [ "${MIRROR_MODE:-standalone}" = app ]; then
    MIRROR_CALDAV_APP_PASSWORD=$(jq -r '.caldav_password // empty' /data/options.json)
    MIRROR_BKK_API_KEY=$(jq -r '.bkk_key // empty' /data/options.json)
    export MIRROR_CALDAV_APP_PASSWORD MIRROR_BKK_API_KEY
fi
exec magic-mirror
