# Magic Mirror

A household dashboard for a portrait screen. It is passive by default. The Home Assistant App supports [optional lighting controls](magic_mirror/DOCS.md#optional-lighting-controls-in-015). Standalone is always read-only. One Axum process serves a black, high-contrast display with local fonts, a clock, weather and air quality, room sensors, a CO₂ chart, calendars, BKK departures and headlines. There is no frontend build or database.

**[Install through Home Assistant](magic_mirror/DOCS.md)** using the Git repository URL `https://github.com/david-hajnal/mushroom`. Supervisor pulls the matching version of `ghcr.io/david-hajnal/mushroom` for aarch64 or amd64. Sensors are opt-in. See [release and promotion](RELEASE.md).

## Standalone

With Rust and Cargo installed, run from the project root.

```sh
cargo run --locked
# In another terminal
curl -fsS http://127.0.0.1:3000/api/v1/health
```

Open <http://127.0.0.1:3000/>. By default only Open-Meteo is enabled. For customization copy [the template](config/mirror.example.toml) to an unused path, remove the illustrative RSS feed, edit it and start the same binary.

```sh
cp -n config/mirror.example.toml config/mirror.toml
MIRROR_CONFIG=config/mirror.toml cargo run --locked
```

Standalone precedence is environment, then `MIRROR_CONFIG` (default `config.toml`), then built-ins. An absent file uses defaults. Server overrides include `MIRROR_BIND`, `MIRROR_STATIC_DIR` and `MIRROR_SNAPSHOT_PATH`. Keep the unauthenticated listener on loopback. For optional Home Assistant access use a dedicated non-admin Core user, store its long-lived token in the service environment as `MIRROR_HA_TOKEN`, and set `MIRROR_HA_URL` to the trusted Core origin without `/api`. Setting the URL in the environment enables the provider. Prefer HTTPS with a trusted certificate. Never put tokens in TOML, browser storage or a URL.

The same image runs standalone. This example publishes only to the local machine.

```sh
docker build -t magic-mirror:local .
docker run --rm --init -p 127.0.0.1:3000:3000 \
  -e MIRROR_BIND=0.0.0.0:3000 -e MIRROR_SNAPSHOT_PATH=/data/snapshot.json \
  -v magic-mirror-data:/data magic-mirror:local
```

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-features
node --test tests/frontend/*.cjs
cargo build --release --locked
docker build --platform linux/arm64 -t magic-mirror:ha-test .
sh deploy/package-app.sh
python3 deploy/validate-app.py
```

The optional `python3 tests/app_smoke.py` check uses PyYAML and a disposable internal Docker network on a local ARM64 engine with the image built above. It simulates the Supervisor and Core without contacting a real installation.

Rust HTTP fixtures use loopback ports. Node is only needed for frontend tests. The typed config is shared by TOML and App options. `src/refresh.rs` polls providers independently of page views. `src/home.rs` polls configured states and filtered history. The App uses the existing Supervisor token for optional light actions in `src/lighting.rs`. `chrono-tz` validates timezone names and the frontend uses browser Intl for local wall time. The server persists filtered data atomically at the configured interval and on SIGTERM or Ctrl-C.

- `GET /api/v1/dashboard` preserves the four existing sections and adds provider statuses, last success times, forecast, periods and optional `home_assistant`. Use the individual forecast and AQI statuses before reading numeric weather fields. Missing numeric data uses placeholders for compatibility. Empty timestamps mean no known success.
- `POST /api/v1/lighting/{key}` takes one JSON field, either `on` (boolean), `brightness_pct` (1–100) or `color_temp_kelvin` (device bounds). The dashboard supplies a configuration key for eligible lights. The server selects the entity and action. Commands require authenticated same-origin Ingress and are limited to one every 200 ms across the App.
- `GET /api/v1/health` returns HTTP 200 with `status: ok` for liveness. Check `providers` for fresh, stale or unavailable data. Disabled providers are unavailable.
- `GET /api/v1/calendars` returns pairs of opaque ID prefixes and display names. Browser visibility preferences may need to be reselected after migration from URL-based IDs.

Weather and air quality from [Open-Meteo](https://open-meteo.com/) and [CAMS](https://atmosphere.copernicus.eu/). Transit data from [BKK Zrt.](https://opendata.bkk.hu/). Data attribution under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The display filters and reformats these sources.

See [Optional Home Assistant devices](HA_DEVICES.md) for owner-run discovery, supported measurements and display configuration.

## Seasonal pixel art

To show the Christmas cards, set `enabled = true` under `[display.pixel_art]` in the [standalone template](config/mirror.example.toml) and include `"pixel_art"` in the desired `display.periods` sections. The [App guide](magic_mirror/DOCS.md#seasonal-pixel-art) explains the schedule, date range and ordered scenes. The defaults leave existing displays unchanged.

For the optional browser check, run `node tests/pixel-art-browser.cjs` with Playwright and its Chromium available in the development environment. Set `CHROMIUM_PATH` to use an existing executable. The check intercepts requests with synthetic data, compares page heights and writes screenshots and 48 deterministic frames to a fresh temporary directory. In that directory, generate a six-second review loop with FFmpeg using `ffmpeg -framerate 8 -i frame%02d.png -filter_complex 'split[a][b];[a]palettegen[p];[b][p]paletteuse=dither=none' -loop 0 christmas.gif`.
