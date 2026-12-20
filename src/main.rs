mod api;
mod backoff;
mod calendar;
mod config;
mod home;
mod news;
mod persistence;
mod refresh;
mod transit;
mod weather;

use std::net::SocketAddr;
use std::sync::Arc;

use axum::{
    body::Body,
    http::{header, Request},
    middleware,
    response::Response,
    routing::get,
    Router,
};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::trace::TraceLayer;

use config::Config;

/// Minimal security headers applied to every response (spec §9).
async fn security_headers(req: Request<Body>, next: middleware::Next) -> Response {
    let api = req.uri().path().starts_with("/api/");
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        "nosniff".parse().expect("static header value"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        "no-referrer".parse().expect("static header value"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; script-src 'self'; style-src 'self'; font-src 'self'; \
         img-src 'self' data:; connect-src 'self'"
            .parse()
            .expect("static header value"),
    );
    // The mirror is an always-on kiosk: without an explicit Cache-Control,
    // browsers heuristically cache assets (e.g. app.js) by Last-Modified age
    // and keep serving stale code after a deploy. `no-cache` forces
    // revalidation on every load (cheap: the server already sends
    // Last-Modified / ETag, so unchanged files are 304s).
    headers.insert(
        header::CACHE_CONTROL,
        (if api { "no-store" } else { "no-cache" })
            .parse()
            .expect("static header value"),
    );
    res
}

async fn supervisor_only(req: Request<Body>, next: middleware::Next) -> Response {
    let peer = req
        .extensions()
        .get::<axum::extract::ConnectInfo<SocketAddr>>();
    if peer.is_none_or(|p| p.0.ip() != std::net::Ipv4Addr::new(172, 30, 32, 2)) {
        return axum::response::IntoResponse::into_response(axum::http::StatusCode::FORBIDDEN);
    }
    let mut res = next.run(req).await;
    res.headers_mut().append(
        header::CONTENT_SECURITY_POLICY,
        "frame-ancestors 'self'".parse().unwrap(),
    );
    res
}

async fn bounded_body(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, backoff::FetchError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(backoff::FetchError::Network)?
    {
        if bytes.len() + chunk.len() > limit {
            return Err(backoff::FetchError::Other("response too large".into()));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn bounded_text(response: reqwest::Response) -> Result<String, backoff::FetchError> {
    let bytes = bounded_body(response, 4 * 1024 * 1024).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
async fn build_router(cfg: Config) -> Router {
    router(refresh::AppState::new(cfg).await)
}

fn router(state: Arc<refresh::AppState>) -> Router {
    let static_dir = &state.config.static_dir;
    let app = Router::new()
        .route("/api/v1/dashboard", get(api::dashboard))
        .route(
            "/api/v1/lighting/{key}",
            axum::routing::post(home::command).layer(axum::extract::DefaultBodyLimit::max(512)),
        )
        .route("/api/v1/health", get(api::health))
        .route("/api/v1/calendars", get(api::calendars))
        .route_service("/", ServeFile::new(format!("{static_dir}/index.html")))
        .nest_service("/assets", ServeDir::new(format!("{static_dir}/assets")))
        .layer(middleware::from_fn(security_headers))
        .layer(TraceLayer::new_for_http());
    let app = if state.config.mode == config::Mode::App {
        app.layer(middleware::from_fn(supervisor_only))
    } else {
        app
    };
    app.with_state(state)
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("configuration error: {e}");
        std::process::exit(1)
    });
    let listener = tokio::net::TcpListener::bind(&cfg.server.bind).await?;
    println!(
        "event=listening mode={:?} bind={}",
        cfg.mode, cfg.server.bind
    );
    let state = refresh::AppState::new(cfg).await;
    let app = router(state.clone());
    let workers = state.clone();
    let polling = tokio::spawn(async move { workers.run().await });
    let (stop, mut stopped) = tokio::sync::oneshot::channel::<()>();
    let writer = state.clone();
    let saving = tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stopped => break,
                _ = tokio::time::sleep(std::time::Duration::from_secs(writer.config.snapshot_secs)) => writer.save().await,
            }
        }
        writer.save().await;
    });
    let result = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await;
    polling.abort();
    let _ = polling.await;
    let _ = stop.send(());
    saving.await.map_err(std::io::Error::other)?;
    println!("event=stopped");
    result
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {_=term.recv()=>{},_=tokio::signal::ctrl_c()=>{}}
    }
    #[cfg(not(unix))]
    let _ = tokio::signal::ctrl_c().await;
}

#[cfg(test)]
mod tests {
    //! In-process endpoint verification.
    //!
    //! These tests drive the real router (including the security-header
    //! middleware and the static-file services) through
    //! `tower::ServiceExt::oneshot`, so no port is bound and no live server
    //! process is required.

    use std::path::Path;

    use axum::body::Body;
    use axum::http::{header, Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::build_router;
    use crate::config::Config;

    /// A config pointing at the repository's real `static/` directory so the
    /// static-file services resolve the same files a production run would.
    ///
    /// The snapshot path is a unique temp file per test process so the
    /// in-process tests never pollute the repository (or each other) with
    /// persisted last-good data.
    fn test_config() -> Config {
        let mut cfg = Config {
            static_dir: format!("{}/static", env!("CARGO_MANIFEST_DIR")),
            ..Config::default()
        };
        static COUNTER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        cfg.snapshot_path = std::env::temp_dir()
            .join(format!(
                "mm-test-snapshot-{}-{}.json",
                std::process::id(),
                n
            ))
            .to_string_lossy()
            .into_owned();
        cfg
    }

    /// Issue a request against the router and collect the full response.
    async fn call(
        method: &str,
        uri: &str,
    ) -> (axum::http::StatusCode, axum::http::HeaderMap, String) {
        let app = build_router(test_config()).await;
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::empty())
            .expect("valid request");
        let res = app.oneshot(req).await.expect("router responded");
        let status = res.status();
        let headers = res.headers().clone();
        let body = res.into_body().collect().await.expect("body collected");
        let bytes = body.to_bytes();
        let text = String::from_utf8_lossy(&bytes).into_owned();
        (status, headers, text)
    }

    #[tokio::test]
    async fn dashboard_returns_spec_shape() {
        let (status, headers, body) = call("GET", "/api/v1/dashboard").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap_or(""))
            .unwrap_or("")
            .starts_with("application/json"));

        let v: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");

        // Top-level keys required by spec §5.
        for key in [
            "generated_at",
            "timezone",
            "calendar",
            "weather",
            "transit",
            "news",
        ] {
            assert!(v.get(key).is_some(), "missing top-level key: {key}");
        }

        // Calendar section.
        let cal = &v["calendar"];
        assert_eq!(cal["status"], "unavailable");
        assert!(cal["events"].as_array().unwrap().is_empty());

        // The numeric fields remain well-typed even on a cold start.
        let wx = &v["weather"];
        let wx_status = wx["status"].as_str().unwrap_or("");
        assert!(
            matches!(wx_status, "fresh" | "stale" | "unavailable"),
            "unexpected weather status: {wx_status:?}"
        );
        assert!(wx["temperature_c"].as_f64().is_some());
        assert!(wx["condition_code"].as_i64().is_some());
        assert!(wx["pressure_hpa"].as_i64().is_some());
        assert!(wx["european_aqi"].as_i64().is_some());

        // Transit section.
        let tr = &v["transit"];
        assert_eq!(tr["status"], "unavailable");
        assert!(tr["departures"].as_array().unwrap().is_empty());

        // News section. Slice 3 fetches live from the configured RSS/Atom
        // feeds, so the status is "fresh" when feeds are configured and
        // reachable, and degrades to "stale" / "unavailable" (with an empty
        // items array) when no feeds are configured or they are unreachable.
        // The fields must always be present and well-typed either way.
        let ns = &v["news"];
        let ns_status = ns["status"].as_str().unwrap_or("");
        assert!(
            matches!(ns_status, "fresh" | "stale" | "unavailable"),
            "unexpected news status: {ns_status:?}"
        );
        assert!(ns["items"].is_array(), "news items must be an array");
        // When items are present they must carry the spec §5 keys.
        if let Some(items) = ns["items"].as_array() {
            for item in items {
                for key in ["id", "source", "title", "published_at"] {
                    assert!(item.get(key).is_some(), "headline missing key: {key}");
                }
            }
        }
    }

    #[tokio::test]
    async fn calendar_list_is_empty_before_discovery() {
        let (status, _, body) = call("GET", "/api/v1/calendars").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert_eq!(body, "[]");
    }

    #[tokio::test]
    async fn health_returns_ok() {
        let (status, _headers, body) = call("GET", "/api/v1/health").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).expect("valid JSON");
        assert_eq!(v["status"], "ok");
        assert_eq!(v["providers"]["calendar"], "unavailable");
        assert_eq!(v["providers"]["weather"], "unavailable");
        assert_eq!(v["providers"]["transit"], "unavailable");
        assert_eq!(v["providers"]["news"], "unavailable");
    }

    #[tokio::test]
    async fn root_serves_authored_html_without_cdn() {
        let (status, headers, body) = call("GET", "/").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap_or(""))
            .unwrap_or("")
            .starts_with("text/html"));

        // No external CDN references (spec §6: self-hosted assets only).
        assert!(!body.contains("cdn.tailwindcss.com"), "Tailwind CDN found");
        assert!(
            !body.contains("fonts.googleapis.com"),
            "Google Fonts CDN found"
        );
        assert!(
            !body.contains("fonts.gstatic.com"),
            "Google Fonts CDN found"
        );
        assert!(!body.contains("unpkg.com"), "unpkg CDN found");
        assert!(!body.contains("jsdelivr.net"), "jsDelivr CDN found");

        // References the authored assets.
        assert!(
            body.contains("./assets/style.css"),
            "missing style.css reference"
        );
        assert!(body.contains("./assets/app.js"), "missing app.js reference");
    }

    #[tokio::test]
    async fn assets_serve_css_and_fonts_with_correct_content_types() {
        // CSS.
        let (status, headers, _body) = call("GET", "/assets/style.css").await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap_or(""))
            .unwrap_or("")
            .starts_with("text/css"));

        // A font file (Chivo variable, latin subset).
        let font_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("static/assets/fonts");
        let font_file = std::fs::read_dir(&font_path)
            .expect("fonts dir exists")
            .flatten()
            .find(|e| e.path().extension().map(|x| x == "woff2").unwrap_or(false))
            .expect("at least one woff2 font")
            .file_name()
            .to_string_lossy()
            .into_owned();
        let uri = format!("/assets/fonts/{font_file}");
        let (status, headers, _body) = call("GET", &uri).await;
        assert_eq!(status, axum::http::StatusCode::OK);
        assert!(headers
            .get(header::CONTENT_TYPE)
            .map(|v| v.to_str().unwrap_or(""))
            .unwrap_or("")
            .starts_with("font/woff2"));
    }

    #[tokio::test]
    async fn security_headers_present_on_all_responses() {
        for uri in [
            "/",
            "/api/v1/dashboard",
            "/api/v1/health",
            "/assets/style.css",
        ] {
            let (_status, headers, _body) = call("GET", uri).await;
            assert_eq!(
                headers
                    .get(header::X_CONTENT_TYPE_OPTIONS)
                    .map(|v| v.to_str().unwrap_or("")),
                Some("nosniff"),
                "missing X-Content-Type-Options on {uri}"
            );
            assert!(
                headers.get(header::CONTENT_SECURITY_POLICY).is_some(),
                "missing CSP on {uri}"
            );
            assert!(
                headers.get(header::REFERRER_POLICY).is_some(),
                "missing Referrer-Policy on {uri}"
            );
        }
    }

    #[tokio::test]
    async fn ingress_requires_actual_supervisor_peer_even_with_spoofed_headers() {
        let mut cfg = test_config();
        cfg.mode = super::config::Mode::App;
        let app = build_router(cfg).await;
        for (addr, status) in [("172.30.32.2:3001", 200), ("127.0.0.1:8099", 403)] {
            for uri in [
                "/",
                "/assets/app.js",
                "/api/v1/dashboard",
                "/api/v1/health",
                "/api/v1/calendars",
            ] {
                let req = Request::builder()
                    .uri(uri)
                    .extension(axum::extract::ConnectInfo(
                        addr.parse::<std::net::SocketAddr>().unwrap(),
                    ))
                    .header("X-Forwarded-For", "172.30.32.2")
                    .header("X-Forwarded-Prefix", "/api/hassio_ingress/test/")
                    .body(Body::empty())
                    .unwrap();
                let res = app.clone().oneshot(req).await.unwrap();
                assert_eq!(res.status(), status);
                if status == 200 && uri.starts_with("/api/") {
                    assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store")
                }
            }
        }
    }

    #[tokio::test]
    async fn slow_sensor_does_not_block_news_and_restart_is_stale() {
        use crate::refresh::AppState;
        use axum::{routing::get, Json, Router};
        use std::time::Duration;
        let mock=Router::new()
            .route("/api/states/{id}",get(|req:axum::extract::Request|async move{
                assert_eq!(req.headers()[header::AUTHORIZATION],"Bearer test-secret");
                let id=req.uri().path().rsplit('/').next().unwrap();
                if !id.ends_with("temperature"){tokio::time::sleep(Duration::from_secs(8)).await}
                Json(serde_json::json!({"state":"21.5","entity_id":id,"last_updated":chrono::Utc::now(),"attributes":{"unit_of_measurement":"°C","private":"hidden"}}))
            }))
            .route("/feed",get(||async{"<rss><channel><item><title>News</title><guid>n1</guid></item></channel></rss>"}));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
        let mut cfg = test_config();
        cfg.open_meteo = false;
        cfg.home_assistant.enabled = true;
        cfg.home_assistant.living_temperature = "sensor.example_living_temperature".into();
        cfg.home_assistant.co2 = "sensor.example_co2".into();
        cfg.home_assistant.url = base.clone();
        cfg.home_assistant.token = Some("test-secret".into());
        cfg.home_assistant.history_hours = 0;
        cfg.news.feeds.push(crate::config::FeedConfig {
            url: format!("{base}/feed"),
            name: "Test".into(),
        });
        let state = AppState::new(cfg.clone()).await;
        let w = state.clone();
        let workers = tokio::spawn(async move { w.run().await });
        let app = super::router(state.clone());
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let res = app
                    .clone()
                    .oneshot(
                        Request::builder()
                            .uri("/api/v1/dashboard")
                            .body(Body::empty())
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                let bytes = res.into_body().collect().await.unwrap().to_bytes();
                let body = std::str::from_utf8(&bytes).unwrap();
                assert!(!body.contains("test-secret") && !body.contains("hidden"));
                let json: serde_json::Value = serde_json::from_str(body).unwrap();
                if json["news"]["status"] == "fresh"
                    && json["home_assistant"]["readings"]["living_temperature"]["value"] == "21.5"
                {
                    assert_eq!(json["providers"]["home_assistant"], "unavailable");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        workers.abort();
        state.save().await;
        let saved = std::fs::read_to_string(&cfg.snapshot_path).unwrap();
        assert!(!saved.contains("test-secret"));
        let restored = AppState::new(cfg.clone()).await;
        let Json(d) =
            crate::api::dashboard(axum::extract::State(restored), Default::default()).await;
        assert_eq!(d.news.status, crate::api::Status::Stale);
        assert_eq!(
            d.home_assistant.unwrap().readings["living_temperature"].status,
            crate::api::Status::Stale
        );
        std::fs::remove_file(cfg.snapshot_path).unwrap();
    }
}
