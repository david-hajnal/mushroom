use super::*;
use crate::{
    config::{Config, Mode},
    refresh::AppState,
};
use axum::{
    extract::{Path, State as App},
    http::{HeaderMap, StatusCode as Code},
    Json,
};
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Light {
    fetched_at: DateTime<Utc>,
    on: bool,
    dimmable: bool,
    percent: Option<u32>,
    bounds: Option<(u32, u32)>,
    kelvin: Option<u32>,
}

impl Light {
    pub(super) fn new(a: &Attributes, on: bool) -> Self {
        let modes = a.supported_color_modes.as_deref().unwrap_or_default();
        let dimmable = modes.iter().any(|m| {
            matches!(
                m.as_str(),
                "brightness" | "color_temp" | "hs" | "xy" | "rgb" | "rgbw" | "rgbww" | "white"
            )
        });
        let bounds = a
            .min_color_temp_kelvin
            .zip(a.max_color_temp_kelvin)
            .filter(|(lo, hi)| *lo > 0 && lo < hi && modes.iter().any(|m| m == "color_temp"));
        Self {
            fetched_at: Utc::now(),
            on,
            dimmable,
            bounds,
            percent: a
                .brightness
                .as_ref()
                .and_then(|b| b.as_u64())
                .filter(|b| *b <= 255)
                .map(|b| (b as u32 * 100 + 127) / 255),
            kelvin: a
                .color_temp_kelvin
                .filter(|k| bounds.is_some_and(|(lo, hi)| (lo..=hi).contains(k))),
        }
    }
}

impl Reading {
    pub(super) fn current(&self, now: DateTime<Utc>, ttl: i64) -> bool {
        let at = self
            .light
            .as_ref()
            .map_or(self.updated_at, |l| l.fetched_at);
        (now - at).num_seconds() <= ttl && at <= now + chrono::Duration::minutes(5)
    }
}

fn enabled(c: &Config) -> bool {
    let h = &c.home_assistant;
    c.mode == Mode::App
        && h.enabled
        && h.controls.enabled
        && h.controls.lighting
        && h.token.as_ref().is_some_and(|t| !t.trim().is_empty())
}

impl HomeSection {
    pub fn configure_controls(&mut self, c: &Config, authenticated: bool) {
        let ha = &c.home_assistant;
        for ((key, d), view) in ha.active_devices().zip(&mut self.devices) {
            if let Some(r) = &mut view.reading {
                if authenticated
                    && enabled(c)
                    && d.group == DeviceGroup::Lighting
                    && r.status == Status::Fresh
                    && r.light.is_some()
                {
                    view.control = Some((key, ha.controls.auto_close_secs));
                } else {
                    r.light = None;
                }
            }
        }
    }
}

// App routes already require the actual Supervisor socket peer. Supervisor
// strips incoming remote-user headers and injects its authenticated identity.
fn authorized(h: &HeaderMap) -> bool {
    let header = |name: &str| h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("");
    let host = header("x-forwarded-host");
    let origin = header("origin");
    let proto = header("x-forwarded-proto");
    !header("x-remote-user-id").trim().is_empty()
        && !host.is_empty()
        && matches!(proto, "https" | "http")
        && origin == format!("{proto}://{host}")
        && matches!(header("sec-fetch-site"), "" | "same-origin")
        && header("x-mirror-control") == "1"
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    On(bool),
    BrightnessPct(u32),
    ColorTempKelvin(u32),
}

impl Command {
    fn service(&self, l: &Light, id: &str) -> Result<(&'static str, serde_json::Value), Code> {
        let mut body = serde_json::json!({"entity_id":id});
        match *self {
            Self::On(false) => return Ok(("turn_off", body)),
            Self::On(true) => (),
            Self::BrightnessPct(p @ 1..=100) if l.on && l.dimmable => {
                body["brightness_pct"] = p.into()
            }
            Self::ColorTempKelvin(k)
                if l.on && l.bounds.is_some_and(|(lo, hi)| (lo..=hi).contains(&k)) =>
            {
                body["color_temp_kelvin"] = k.into()
            }
            _ => return Err(Code::UNPROCESSABLE_ENTITY),
        }
        Ok(("turn_on", body))
    }
    fn matches(&self, l: &Light) -> bool {
        match *self {
            Self::On(on) => on == l.on,
            Self::BrightnessPct(p) => l.on && l.percent == Some(p),
            Self::ColorTempKelvin(k) => l.on && l.kelvin.is_some_and(|v| k.abs_diff(v) <= 25),
        }
    }
}

pub async fn command(
    App(state): App<Arc<AppState>>,
    Path(key): Path<String>,
    headers: HeaderMap,
    Json(cmd): Json<Command>,
) -> Result<Code, Code> {
    if !enabled(&state.config) || !authorized(&headers) {
        return Err(Code::FORBIDDEN);
    }
    let cfg = &state.config.home_assistant;
    let (_, d) = cfg
        .active_devices()
        .find(|(k, d)| {
            *k == key && d.group == DeviceGroup::Lighting && d.entity_id.starts_with("light.")
        })
        .ok_or(Code::NOT_FOUND)?;
    let cache = &state.home;
    let _lock = tokio::time::timeout(Duration::from_secs(2), cache.lock_light(&key))
        .await
        .map_err(|_| Code::TOO_MANY_REQUESTS)?;
    let id = &d.entity_id;
    let light = cache
        .current_light(cfg, &key, id)
        .await
        .ok_or(Code::CONFLICT)?;
    cmd.service(&light, id)?;
    {
        let mut last = cache.last_command.lock().await;
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(200)) {
            return Err(Code::TOO_MANY_REQUESTS);
        }
        *last = Some(std::time::Instant::now());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(state.config.timeout_secs.min(2)))
        .build()
        .map_err(|_| Code::INTERNAL_SERVER_ERROR)?;
    // A slider must not wake a light switched off since the last poll.
    let mut retry = retry_policy();
    let light = if matches!(cmd, Command::On(_)) {
        light
    } else {
        cache
            .refresh_entity(&client, cfg, &key, id, Some(d), &mut retry)
            .await;
        cache
            .current_light(cfg, &key, id)
            .await
            .ok_or(Code::BAD_GATEWAY)?
    };
    let (service, body) = cmd.service(&light, id)?;
    let result = client
        .post(format!("{}/api/services/light/{service}", cfg.url))
        .bearer_auth(cfg.token.as_deref().unwrap_or_default())
        .json(&body)
        .send()
        .await;
    let failure = match result {
        Ok(r) if r.status().is_success() => None,
        Err(e) if e.is_timeout() => Some(Code::GATEWAY_TIMEOUT),
        _ => Some(Code::BAD_GATEWAY),
    };
    for delay in [0, 350, 900] {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        cache
            .refresh_entity(&client, cfg, &key, id, Some(d), &mut retry)
            .await;
        if let Some(code) = failure {
            return Err(code);
        }
        let observed = cache
            .current_light(cfg, &key, id)
            .await
            .ok_or(Code::BAD_GATEWAY)?;
        if cmd.matches(&observed) {
            return Ok(Code::NO_CONTENT);
        }
    }
    Err(Code::CONFLICT)
}

impl HomeCache {
    async fn current_light(&self, cfg: &HomeConfig, key: &str, id: &str) -> Option<Light> {
        let guard = self.snapshot.read().await;
        let s = guard.as_ref()?;
        if s.sources.get(key)? != id {
            return None;
        }
        let r = s.readings.get(key)?;
        (r.status == Status::Fresh && r.current(Utc::now(), cfg.stale_secs))
            .then(|| r.light.clone())
            .flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::Body,
        extract::State as Shared,
        http::Request,
        routing::{get as read, post},
        Router,
    };
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use tower::ServiceExt;

    fn config() -> Config {
        let mut c:Config=serde_json::from_value(json!({"home_assistant":{"enabled":true,"enabled_groups":["lighting"],"devices":[{"group":"lighting","label":"Example","entity_id":"light.example"}],"controls":{"enabled":true,"lighting":true}}})).unwrap();
        c.mode = Mode::App;
        c.snapshot_path = String::new();
        c.timeout_secs = 1;
        c.home_assistant.token = Some("fixture".into());
        c
    }
    fn sample(state: &str) -> Value {
        json!({"entity_id":"light.example","state":state,"last_updated":"2020-01-01T00:00:00Z","last_reported":"2020-01-01T00:00:00Z","attributes":{"brightness":128,"supported_color_modes":["color_temp"],"min_color_temp_kelvin":2500,"max_color_temp_kelvin":5000,"color_temp_kelvin":3500}})
    }
    #[test]
    fn strict_commands_and_capabilities() {
        let mut light = Light::new(
            &serde_json::from_value(sample("on")["attributes"].clone()).unwrap(),
            true,
        );
        assert_eq!(light.percent, Some(50));
        for bad in [
            json!({}),
            json!({"service":"toggle"}),
            json!({"on":1}),
            json!({"on":true,"entity_id":"light.other"}),
            json!({"brightness_pct":0.5}),
            json!({"on":false,"brightness_pct":null}),
        ] {
            assert!(serde_json::from_value::<Command>(bad).is_err());
        }
        for (p, valid) in [(0, false), (1, true), (100, true), (101, false)] {
            assert_eq!(
                Command::BrightnessPct(p)
                    .service(&light, "light.example")
                    .is_ok(),
                valid
            );
        }
        for (k, valid) in [(2499, false), (2500, true), (5000, true), (5001, false)] {
            assert_eq!(
                Command::ColorTempKelvin(k)
                    .service(&light, "light.example")
                    .is_ok(),
                valid
            );
        }
        light.on = false;
        assert!(Command::BrightnessPct(20)
            .service(&light, "light.example")
            .is_err());
        let basic = Light::new(&Attributes::default(), true);
        assert!(Command::ColorTempKelvin(3500)
            .service(&basic, "light.example")
            .is_err());
        assert!(Command::BrightnessPct(50)
            .service(&basic, "light.example")
            .is_err());
        assert_eq!(
            Command::On(true).service(&basic, "light.example").unwrap(),
            ("turn_on", json!({"entity_id":"light.example"}))
        );
    }
    #[test]
    fn legacy_config_is_passive() {
        let c: Config = toml::from_str("[home_assistant]\nenabled=false").unwrap();
        assert!(!c.home_assistant.controls.enabled && !c.home_assistant.controls.lighting);
        assert_eq!(c.home_assistant.controls.auto_close_secs, 15);
        assert!(c.validate().is_ok());
    }
    #[derive(Default)]
    struct Mock {
        posts: AtomicUsize,
        reads: AtomicUsize,
        mode: AtomicUsize,
    }
    async fn mock() -> (Arc<AppState>, Arc<Mock>, String) {
        let m = Arc::new(Mock::default());
        let router =
            Router::new()
                .route(
                    "/api/states/light.example",
                    read(|Shared(m): Shared<Arc<Mock>>| async move {
                        let n = m.reads.fetch_add(1, SeqCst);
                        Json(sample(match m.mode.load(SeqCst) {
                            1 => "unknown",
                            2 => "unavailable",
                            3 if n >= 2 => "off",
                            _ => "on",
                        }))
                    }),
                )
                .route(
                    "/api/services/light/turn_off",
                    post(
                        |Shared(m): Shared<Arc<Mock>>,
                         headers: HeaderMap,
                         Json(body): Json<Value>| async move {
                            assert_eq!(headers["authorization"], "Bearer fixture");
                            assert_eq!(body, json!({"entity_id":"light.example"}));
                            m.posts.fetch_add(1, SeqCst);
                            match m.mode.load(SeqCst) {
                                4 => Code::UNAUTHORIZED,
                                5 => {
                                    tokio::time::sleep(Duration::from_secs(3)).await;
                                    Code::OK
                                }
                                _ => Code::OK,
                            }
                        },
                    ),
                )
                .with_state(m.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut c = config();
        c.home_assistant.url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let state = AppState::new(c).await;
        let key = refresh(&state).await;
        (state, m, key)
    }
    async fn refresh(state: &AppState) -> String {
        let cfg = &state.config.home_assistant;
        let (key, d) = cfg.active_devices().next().unwrap();
        state
            .home
            .refresh_entity(
                &reqwest::Client::new(),
                cfg,
                &key,
                &d.entity_id,
                Some(d),
                &mut retry_policy(),
            )
            .await;
        key
    }
    #[tokio::test]
    async fn unchanged_reads_refresh_only_fetch_time_and_restore_stale() {
        let (s, m, key) = mock().await;
        let h = &s.home;
        let cfg = &s.config.home_assistant;
        let first = h.last_good().await.unwrap().readings[&key].clone();
        assert!(first.updated_at < Utc::now() - chrono::Duration::hours(2));
        refresh(&s).await;
        let snap = h.last_good().await.unwrap();
        let r = &snap.readings[&key];
        assert_eq!(first.updated_at, r.updated_at);
        assert!(first.light.unwrap().fetched_at < r.light.as_ref().unwrap().fetched_at);
        assert_eq!(
            h.build_home_section(cfg, Utc::now()).await.status,
            Status::Fresh
        );
        assert_eq!(
            h.build_home_section(cfg, Utc::now() + chrono::Duration::hours(1))
                .await
                .status,
            Status::Stale
        );
        for mode in [1, 2] {
            m.mode.store(mode, SeqCst);
            refresh(&s).await;
            let stale = h.last_good().await.unwrap().readings[&key].clone();
            assert_eq!(stale.status, Status::Stale);
            assert_eq!(
                stale.light.unwrap().fetched_at,
                r.light.as_ref().unwrap().fetched_at
            );
        }
        h.seed(
            serde_json::from_value(serde_json::to_value(snap).unwrap()).unwrap(),
            cfg,
        )
        .await;
        assert_eq!(
            h.build_home_section(cfg, Utc::now()).await.status,
            Status::Stale
        );
    }
    fn request(key: &str) -> Request<Body> {
        Request::post(format!("/api/v1/lighting/{key}"))
            .extension(axum::extract::ConnectInfo(
                "172.30.32.2:3001".parse::<std::net::SocketAddr>().unwrap(),
            ))
            .header("content-type", "application/json")
            .header("origin", "https://example.test")
            .header("x-forwarded-host", "example.test")
            .header("x-forwarded-proto", "https")
            .header("x-remote-user-id", "user")
            .header("x-mirror-control", "1")
            .body(Body::from(r#"{"on":false}"#))
            .unwrap()
    }
    #[tokio::test]
    async fn ingress_identity_origin_mode_and_allowlist() {
        let (s, m, key) = mock().await;
        let app = crate::router(s);
        for header in [
            "origin",
            "x-remote-user-id",
            "x-forwarded-host",
            "x-forwarded-proto",
            "x-mirror-control",
        ] {
            let mut req = request(&key);
            req.headers_mut().remove(header);
            assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 403);
        }
        let mut req = request(&key);
        req.headers_mut()
            .insert("origin", "https://foreign.test".parse().unwrap());
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 403);
        let mut req = request(&key);
        req.extensions_mut().insert(axum::extract::ConnectInfo(
            "127.0.0.1:8099".parse::<std::net::SocketAddr>().unwrap(),
        ));
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 403);
        assert_eq!(
            app.oneshot(request("light.other")).await.unwrap().status(),
            404
        );
        for mode in [Mode::App, Mode::Standalone] {
            let mut c = config();
            c.mode = mode;
            c.home_assistant.controls.enabled = mode == Mode::Standalone;
            assert_eq!(
                crate::build_router(c)
                    .await
                    .oneshot(request(&key))
                    .await
                    .unwrap()
                    .status(),
                403
            );
        }
        assert_eq!(m.posts.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn service_failure_timeout_and_unconfirmed_success() {
        for (mode, expected) in [(4, 502), (5, 504), (0, 409)] {
            let (s, m, key) = mock().await;
            m.mode.store(mode, SeqCst);
            assert_eq!(
                crate::router(s)
                    .oneshot(request(&key))
                    .await
                    .unwrap()
                    .status(),
                expected
            );
            assert_eq!(m.posts.load(SeqCst), 1);
            assert!(m.reads.load(SeqCst) >= 2);
        }
    }
    #[tokio::test]
    async fn slider_checks_power_before_post_and_limits_bursts() {
        let (s, m, key) = mock().await;
        let app = crate::router(s);
        m.mode.store(3, SeqCst);
        m.reads.store(2, SeqCst);
        let mut req = request(&key);
        *req.body_mut() = Body::from(r#"{"brightness_pct":75}"#);
        assert_eq!(app.clone().oneshot(req).await.unwrap().status(), 422);
        assert_eq!(app.oneshot(request(&key)).await.unwrap().status(), 429);
        assert_eq!(m.posts.load(SeqCst), 0);
    }
    #[tokio::test]
    async fn delayed_state_and_concurrent_commands_are_serialized() {
        let (s, m, key) = mock().await;
        m.mode.store(3, SeqCst);
        let app = crate::router(s);
        let (a, b) = tokio::join!(
            app.clone().oneshot(request(&key)),
            app.oneshot(request(&key))
        );
        assert_eq!(a.unwrap().status(), 204);
        assert_eq!(b.unwrap().status(), 204);
        assert_eq!(m.reads.load(SeqCst), 4);
    }
}
