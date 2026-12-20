//! Cached, read-only dashboard and liveness API.
use crate::refresh::AppState;
use axum::{extract::State, Json};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Provider freshness, as defined in spec §5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Fresh,
    Stale,
    Unavailable,
}

/// The combined dashboard payload returned by `GET /api/v1/dashboard`.
#[derive(Debug, Serialize)]
pub struct Dashboard {
    pub enabled: Vec<&'static str>,
    pub pending: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pixel_art: Option<crate::config::PixelArt>,
    pub periods: Vec<crate::config::Period>,
    pub home_assistant: Option<crate::home::HomeSection>,
    pub forecast: Option<crate::weather::ForecastDay>,
    pub providers: ProviderHealth,
    pub last_success: std::collections::BTreeMap<String, String>,
    pub generated_at: String,
    pub timezone: String,
    pub calendar: CalendarSection,
    pub weather: WeatherSection,
    pub transit: TransitSection,
    pub news: NewsSection,
}

#[derive(Debug, Serialize)]
pub struct CalendarSection {
    pub updated_at: String,
    pub status: Status,
    pub events: Vec<Event>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WeatherSection {
    pub updated_at: String,
    pub status: Status,
    pub temperature_c: f64,
    pub condition_code: i32,
    pub pressure_hpa: i32,
    pub european_aqi: i32,
}

#[derive(Debug, Serialize)]
pub struct TransitSection {
    pub updated_at: String,
    pub status: Status,
    pub departures: Vec<Departure>,
}

/// Vehicle mode from provider route metadata; absent legacy data stays neutral.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransitMode {
    Tram,
    Bus,
    Trolleybus,
    Metro,
    Hev,
    Night,
    #[default]
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Departure {
    #[serde(default)]
    pub mode: TransitMode,
    pub stop_id: String,
    pub route: String,
    pub destination: String,
    pub scheduled_time: String,
    pub predicted_time: Option<String>,
    pub realtime: bool,
    pub delay_seconds: i64,
    pub platform: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct NewsSection {
    pub updated_at: String,
    pub status: Status,
    pub items: Vec<Headline>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Headline {
    pub id: String,
    pub source: String,
    pub title: String,
    pub published_at: String,
}

/// Minimal health payload: overall status plus per-provider status.
#[derive(Debug, Serialize)]
pub struct Health {
    pub status: String,
    pub providers: ProviderHealth,
}

#[derive(Debug, Serialize)]
pub struct ProviderHealth {
    pub home_assistant: Status,
    pub history: Status,
    pub forecast: Status,
    pub aqi: Status,
    pub calendar: Status,
    pub weather: Status,
    pub transit: Status,
    pub news: Status,
}

/// Current UTC time formatted as an RFC 3339 `...Z` timestamp (second
/// precision), matching the spec §5 examples.
pub fn now_utc() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

pub fn identifier(value: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}

/// Keep the prefix relationship used by the visibility menu without exposing
/// server paths or event UIDs. Already-sanitized snapshots are idempotent.
pub fn privacy(events: &mut [Event], calendars: &mut [(String, String)], details: bool) {
    for event in events {
        event.description = None;
        if !details {
            event.title = "Busy".into();
            event.location = None
        }
        if !event.id.starts_with("cal-") {
            let prefix = calendars
                .iter()
                .find(|(id, _)| event.id.starts_with(&format!("{id}:")))
                .map_or(0, |(id, _)| identifier(id));
            event.id = format!("cal-{prefix:x}:{:x}", identifier(&event.id));
        }
    }
    for (i, (id, name)) in calendars.iter_mut().enumerate() {
        if !id.starts_with("cal-") {
            *id = format!("cal-{:x}", identifier(&id))
        }
        if !details {
            *name = format!("Calendar {}", i + 1)
        }
    }
}

fn providers(
    meta: &crate::refresh::Refresh,
    home: Option<&crate::home::HomeSection>,
) -> ProviderHealth {
    let forecast = meta.status("forecast");
    let aqi = meta.status("aqi");
    ProviderHealth {
        calendar: meta.status("calendar"),
        transit: meta.status("transit"),
        news: meta.status("news"),
        weather: crate::weather::worst_status(forecast, aqi),
        forecast,
        aqi,
        home_assistant: home.map_or(Status::Unavailable, |h| h.status),
        history: home.map_or(Status::Unavailable, |h| h.history_status),
    }
}

async fn indoor(state: &AppState) -> Option<crate::home::HomeSection> {
    let cfg = &state.config.home_assistant;
    if cfg.enabled {
        Some(state.home.build_home_section(cfg, chrono::Utc::now()).await)
    } else {
        None
    }
}

pub async fn dashboard(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Json<Dashboard> {
    let authenticated = headers
        .get("x-remote-user-id")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|id| !id.trim().is_empty());
    let cfg = &state.config;
    let now = now_utc();
    // Workers publish status after writing data. Read it first so a cold
    // snapshot cannot acquire a fresh status while we assemble the response.
    let meta = state.refresh.read().await.clone();
    let snap = state.snapshot().await;
    let mut home_assistant = indoor(&state).await;
    if let Some(home) = &mut home_assistant {
        home.configure_controls(&state.config, authenticated);
    }
    let providers = providers(&meta, home_assistant.as_ref());
    let (current, aqi) = snap
        .weather
        .map(|w| (w.forecast, w.aqi))
        .unwrap_or_default();
    let forecast = current.as_ref().and_then(|f| f.tomorrow.clone());
    let mut weather = crate::weather::build_weather_section(
        meta.timestamp("forecast"),
        current,
        aqi,
        WeatherSection {
            updated_at: String::new(),
            status: Status::Unavailable,
            temperature_c: 0.,
            condition_code: -1,
            pressure_hpa: 0,
            european_aqi: -1,
        },
    );
    weather.status = providers.weather;
    let mut calendar = crate::calendar::build_calendar_section(
        meta.timestamp("calendar"),
        providers.calendar,
        snap.calendar,
        CalendarSection {
            updated_at: String::new(),
            status: Status::Unavailable,
            events: vec![],
        },
    );
    crate::calendar::filter_display_events(
        &mut calendar.events,
        chrono::Utc::now(),
        cfg.calendar.lookahead_days,
    );
    let mut transit = crate::transit::build_transit_section(
        now.clone(),
        providers.transit,
        snap.transit,
        TransitSection {
            updated_at: String::new(),
            status: Status::Unavailable,
            departures: vec![],
        },
    );
    transit.updated_at = meta.timestamp("transit");
    let news = crate::news::build_news_section(meta.timestamp("news"), providers.news, snap.news);
    let enabled: Vec<_> = [
        ("calendar", cfg.calendar.enabled),
        ("transit", cfg.transit.enabled),
        ("news", !cfg.news.feeds.is_empty()),
        ("forecast", cfg.open_meteo),
        ("aqi", cfg.open_meteo),
    ]
    .into_iter()
    .filter_map(|(key, on)| on.then_some(key))
    .collect();
    let pending = enabled
        .iter()
        .copied()
        .filter(|key| !meta.status.contains_key(key))
        .collect();
    Json(Dashboard {
        enabled,
        pending,
        generated_at: now,
        timezone: cfg.display.timezone.clone(),
        pixel_art: cfg
            .display
            .pixel_art
            .enabled
            .then(|| cfg.display.pixel_art.clone()),
        periods: cfg.display.periods.clone(),
        calendar,
        weather,
        transit,
        news,
        forecast,
        home_assistant,
        providers,
        last_success: meta.updated,
    })
}

pub async fn health(State(state): State<Arc<AppState>>) -> Json<Health> {
    let home = indoor(&state).await;
    let meta = state.refresh.read().await;
    Json(Health {
        status: "ok".into(),
        providers: providers(&meta, home.as_ref()),
    })
}

pub async fn calendars(State(state): State<Arc<AppState>>) -> Json<Vec<(String, String)>> {
    let mut calendars = state.calendar.calendars().await;
    privacy(&mut [], &mut calendars, state.config.calendar.show_details);
    Json(calendars)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn pending_is_distinct_from_disabled_failed_and_successfully_empty() {
        let mut cfg = crate::config::Config {
            snapshot_path: String::new(),
            open_meteo: false,
            ..Default::default()
        };
        cfg.calendar.enabled = true;
        cfg.transit.enabled = true;
        let state = AppState::new(cfg).await;
        let cold = dashboard(State(state.clone()), Default::default()).await.0;
        assert!(cold.pending.contains(&"calendar") && cold.pending.contains(&"transit"));
        assert!(!cold.enabled.contains(&"forecast"));
        state.calendar.seed(vec![]).await;
        {
            let mut meta = state.refresh.write().await;
            meta.status.insert("calendar", Status::Fresh);
            meta.status.insert("transit", Status::Unavailable);
        }
        let partial = dashboard(State(state.clone()), Default::default()).await.0;
        assert!(!partial.pending.contains(&"calendar") && !partial.pending.contains(&"transit"));
        assert_eq!(partial.calendar.status, Status::Fresh);
        assert!(partial.calendar.events.is_empty());
        assert_eq!(partial.transit.status, Status::Unavailable);
        state.transit.seed(vec![]).await;
        state
            .refresh
            .write()
            .await
            .status
            .insert("transit", Status::Fresh);
        let recovered = dashboard(State(state), Default::default()).await.0;
        assert_eq!(recovered.transit.status, Status::Fresh);
        assert!(recovered.transit.departures.is_empty());
    }

    #[test]
    fn privacy_handles_cached_and_live_calendars() {
        let event = Event {
            id: "https://private/:secret".into(),
            title: "Private".into(),
            description: Some("Description".into()),
            location: Some("Location".into()),
            start: String::new(),
            end: String::new(),
            all_day: false,
        };
        for details in [true, false] {
            let mut events = vec![event.clone()];
            let mut calendars = vec![("https://private/".into(), "Family".into())];
            privacy(&mut events, &mut calendars, details);
            privacy(&mut events, &mut calendars, details);
            let e = &events[0];
            assert_eq!(e.description, None);
            assert!(e.id.starts_with(&format!("{}:", calendars[0].0)));
            assert!(!e.id.contains("private") && !e.id.contains("secret"));
            assert_eq!(e.title, if details { "Private" } else { "Busy" });
            assert_eq!(e.location.is_some(), details);
            assert_eq!(calendars[0].1 == "Family", details);
        }
    }
}
