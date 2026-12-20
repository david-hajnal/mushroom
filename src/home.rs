//! Allowlisted Home Assistant REST adapter. Never fetch the state list.
use std::{collections::BTreeMap, time::Duration};

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

#[path = "lighting.rs"]
mod lighting;
use crate::{
    api::Status,
    backoff::{retry_after_from_response, FetchError, RetryState},
    config::{DeviceGroup, HomeConfig},
    weather::{worst_status, Resolved},
};
pub use lighting::command;
use lighting::Light;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reading {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    light: Option<Light>,
    pub value: String,
    pub unit: String,
    pub updated_at: DateTime<Utc>,
    pub status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Point {
    pub time: i64,
    pub ppm: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Snapshot {
    // Bind persisted readings to their configured entity, even across renames.
    sources: BTreeMap<String, String>,
    readings: BTreeMap<String, Reading>,
    updated_at: Option<DateTime<Utc>>,
    #[serde(skip)]
    attempted: std::collections::BTreeSet<String>,
    #[serde(skip)]
    history_outcome: HistoryOutcome,
    history: Vec<Point>,
    history_at: Option<DateTime<Utc>>,
    #[serde(default)]
    history_hours: i64,
}

#[derive(Debug, Serialize)]
pub struct DeviceView {
    #[serde(skip_serializing_if = "Option::is_none")]
    control: Option<(String, u64)>,
    group: DeviceGroup,
    label: String,
    status: Status,
    pending: bool,
    reading: Option<Reading>,
}

#[derive(Debug, Serialize)]
pub struct HomeSection {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceView>,
    pub updated_at: Option<DateTime<Utc>>,
    pub status: Status,
    pub readings: BTreeMap<String, Reading>,
    pub history: Vec<Point>,
    pub history_hours: i64,
    pub history_status: Status,
    pub history_outcome: HistoryOutcome,
    pub enabled: Vec<&'static str>,
    pub pending: Vec<&'static str>,
}

#[derive(Deserialize)]
struct State {
    entity_id: String,
    state: String,
    last_updated: DateTime<Utc>,
    last_reported: Option<DateTime<Utc>>,
    #[serde(default)]
    attributes: Attributes,
}

#[derive(Default, Deserialize)]
struct Attributes {
    supported_color_modes: Option<Vec<String>>,
    min_color_temp_kelvin: Option<u32>,
    max_color_temp_kelvin: Option<u32>,
    color_temp_kelvin: Option<u32>,
    device_class: Option<String>,
    brightness: Option<serde_json::Value>,
    temperature: Option<f64>,
    temperature_unit: Option<String>,
    unit_of_measurement: Option<String>,
}

fn device_reading(group: DeviceGroup, id: &str, state: State) -> Option<Reading> {
    use DeviceGroup::*;
    let raw = state.state.trim();
    if state.entity_id != id || matches!(raw, "" | "unknown" | "unavailable") {
        return None;
    }
    let unit = state
        .attributes
        .unit_of_measurement
        .as_deref()
        .unwrap_or("");
    let class = state.attributes.device_class.as_deref().unwrap_or("");
    match class {
        "pm1" | "pm25" | "pm10" | "volatile_organic_compounds"
            if !matches!(unit, "µg/m³" | "μg/m³" | "mg/m³") =>
        {
            return None
        }
        "volatile_organic_compounds_parts" if !matches!(unit, "ppm" | "ppb") => return None,
        "aqi" if !matches!(unit, "" | "AQI") => return None,
        "battery" if unit != "%" => return None,
        _ => (),
    }
    let domain = id.split_once('.')?.0;
    let (value, unit) = if domain != "sensor" {
        let value = match raw {
            "on" if domain == "binary_sensor" && class == "connectivity" => "Connected".to_owned(),
            "off" if domain == "binary_sensor" && class == "connectivity" => {
                "Disconnected".to_owned()
            }
            "off" => "Off".to_owned(),
            "on" if group == Lighting => match state
                .attributes
                .brightness
                .as_ref()
                .and_then(|b| b.as_u64())
                .filter(|b| *b <= 255)
            {
                Some(b) => format!("On · {}%", (b * 100 + 127) / 255),
                None => "On".to_owned(),
            },
            "on" => "On".to_owned(),
            _ => return None,
        };
        (value, "")
    } else if class == "temperature" || (class.is_empty() && matches!(unit, "°C" | "°F")) {
        if matches!(group, Electricity | AirQuality) || unit.is_empty() {
            return None;
        }
        return parse_reading("temperature", id, state);
    } else if class == "humidity" {
        if group != Indoor && group != Diagnostics {
            return None;
        }
        return parse_reading("humidity", id, state);
    } else if class == "carbon_dioxide"
        || (group == AirQuality && unit == "ppm" && class.is_empty())
    {
        if group != AirQuality && group != Diagnostics {
            return None;
        }
        return parse_reading("co2", id, state);
    } else if let Ok(v) = raw.parse::<f64>() {
        if !v.is_finite() || (unit == "%" && !(0.0..=100.0).contains(&v)) {
            return None;
        }
        match group {
            Indoor if unit != "%" => return None,
            Electricity
                if !matches!(
                    (class, unit),
                    ("power" | "", "W" | "kW" | "MW")
                        | ("energy" | "", "Wh" | "kWh" | "MWh")
                        | ("voltage", "V")
                ) =>
            {
                return None
            }
            AirQuality
                if v < 0.
                    || !matches!(
                        unit,
                        "" | "AQI" | "ppm" | "ppb" | "µg/m³" | "μg/m³" | "mg/m³"
                    ) =>
            {
                return None
            }
            _ if unit.len() > 20 || unit.chars().any(char::is_control) => return None,
            _ => (),
        }
        (v.to_string(), unit)
    } else {
        // Never forward arbitrary text from a diagnostic sensor.
        let text = raw.to_ascii_lowercase();
        let valid = match group {
            AirQuality => matches!(
                text.as_str(),
                "excellent"
                    | "good"
                    | "fair"
                    | "moderate"
                    | "poor"
                    | "very poor"
                    | "unhealthy"
                    | "hazardous"
            ),
            Purifier => matches!(
                text.as_str(),
                "on" | "off" | "auto" | "idle" | "sleep" | "purifying"
            ),
            Ups | Diagnostics => matches!(
                text.as_str(),
                "online"
                    | "on line"
                    | "on battery"
                    | "on battery battery discharging"
                    | "offline"
                    | "charging"
                    | "discharging"
                    | "ol"
                    | "ob"
                    | "ol chrg"
                    | "ob dischrg"
                    | "ok"
                    | "connected"
                    | "disconnected"
                    | "low battery"
            ),
            _ => false,
        };
        if !valid {
            return None;
        }
        (raw.to_owned(), "")
    };
    Some(Reading {
        light: (group == Lighting).then(|| Light::new(&state.attributes, raw == "on")),
        value,
        unit: unit.into(),
        condition: None,
        updated_at: state.last_reported.unwrap_or(state.last_updated),
        status: Status::Fresh,
    })
}

fn parse_reading(key: &str, id: &str, state: State) -> Option<Reading> {
    let raw = state.state.trim();
    if state.entity_id != id || matches!(raw, "" | "unknown" | "unavailable") || raw.len() > 64 {
        return None;
    }
    let mut unit = state.attributes.unit_of_measurement.unwrap_or_default();
    let mut condition = None;
    let value = if key == "air_quality" {
        raw.to_owned()
    } else {
        let mut v = if key == "weather" {
            unit = state.attributes.temperature_unit?;
            condition = Some(raw.to_owned());
            state.attributes.temperature?
        } else {
            raw.parse::<f64>().ok()?
        };
        if !v.is_finite() {
            return None;
        }
        if key.ends_with("temperature") || key == "weather" {
            v = match unit.as_str() {
                "°F" => (v - 32.) * 5. / 9.,
                "°C" | "" => v,
                _ => return None,
            };
            unit = "°C".into();
        }
        if key.ends_with("humidity")
            && (!(0.0..=100.0).contains(&v) || !matches!(unit.as_str(), "" | "%"))
        {
            return None;
        }
        if key == "co2" && (v <= 0. || !matches!(unit.as_str(), "" | "ppm")) {
            return None;
        }
        if unit.is_empty() {
            if key == "co2" {
                unit = "ppm".into()
            } else if key.ends_with("humidity") {
                unit = "%".into()
            }
        }
        v.to_string()
    };
    Some(Reading {
        light: None,
        value,
        unit,
        condition,
        updated_at: state.last_reported.unwrap_or(state.last_updated),
        status: Status::Fresh,
    })
}

#[derive(Deserialize)]
struct Change {
    last_changed: DateTime<Utc>,
    state: String,
}

fn aggregate(changes: Vec<Change>, start: i64, end: i64) -> Vec<Point> {
    // Recorder reports transitions. Weight only known seconds within this response.
    let mut states = BTreeMap::new();
    for change in changes {
        let t = change.last_changed.timestamp();
        if t < end {
            states.insert(
                t,
                change
                    .state
                    .parse::<f64>()
                    .ok()
                    .filter(|v| v.is_finite() && *v > 0.),
            );
        }
    }
    let mut buckets = BTreeMap::new();
    let mut iter = states.into_iter().peekable();
    while let Some((t, value)) = iter.next() {
        let Some(ppm) = value else { continue };
        let until = iter.peek().map_or(end, |(t, _)| *t);
        let mut cursor = t.max(start);
        while cursor < until {
            let time = cursor.div_euclid(300) * 300;
            let next = until.min(time + 300);
            let seconds = (next - cursor) as f64;
            let (mean, duration) = buckets.entry(time).or_insert((0., 0.));
            *duration += seconds;
            *mean += (ppm - *mean) * (seconds / *duration);
            cursor = next;
        }
    }
    buckets
        .into_iter()
        .map(|(time, (ppm, _))| Point { time, ppm })
        .collect()
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryOutcome {
    #[default]
    Loading,
    Success,
    Empty,
    Failed,
}

async fn get<T: serde::de::DeserializeOwned>(
    req: reqwest::RequestBuilder,
    cfg: &HomeConfig,
    limit: usize,
) -> Result<T, FetchError> {
    let resp = req
        .bearer_auth(cfg.token.as_deref().unwrap_or_default())
        .send()
        .await
        .map_err(FetchError::Network)?;
    if !resp.status().is_success() {
        return Err(FetchError::Http {
            status: resp.status(),
            retry_after: retry_after_from_response(&resp),
        });
    }
    let bytes = crate::bounded_body(resp, limit).await?;
    serde_json::from_slice(&bytes)
        .map_err(|_| FetchError::Parse("invalid Home Assistant response".into()))
}

fn failure(key: &str, e: &FetchError) {
    let reason = match e {
        FetchError::Http { status, .. } => status.as_str(),
        FetchError::Network(e) if e.is_timeout() => "timeout",
        FetchError::Network(_) => "network",
        FetchError::Other(reason) if reason == "response too large" => "response_too_large",
        _ => "invalid_response",
    };
    eprintln!("provider=home_assistant field={key} error={reason}");
}

#[derive(Default)]
pub struct HomeCache {
    // Only configured keys can allocate a lock (at most 32).
    lights: tokio::sync::Mutex<BTreeMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
    last_command: tokio::sync::Mutex<Option<std::time::Instant>>,
    snapshot: RwLock<Option<Snapshot>>,
}

impl HomeCache {
    async fn lock_light(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = self
            .lights
            .lock()
            .await
            .entry(key.to_owned())
            .or_default()
            .clone();
        lock.lock_owned().await
    }

    pub async fn seed(&self, mut snap: Snapshot, cfg: &HomeConfig) {
        let mut clean = Snapshot::default();
        for (key, id, _) in cfg.targets() {
            let key = key.as_str();
            if snap.sources.get(key).map(String::as_str) != Some(id) {
                continue;
            }
            clean.sources.insert(key.into(), id.into());
            if let Some(mut reading) = snap.readings.remove(key) {
                reading.status = Status::Stale;
                clean.readings.insert(key.into(), reading);
                clean.updated_at = snap.updated_at;
            }
            if key == "co2" && cfg.history_hours > 0 {
                clean.history = std::mem::take(&mut snap.history);
                clean.history_hours = cfg.history_hours;
                if cfg.history_hours <= snap.history_hours {
                    clean.history_at = snap.history_at;
                }
            }
        }

        *self.snapshot.write().await = Some(clean);
    }

    pub async fn last_good(&self) -> Option<Snapshot> {
        self.snapshot.read().await.clone()
    }

    async fn resolve(
        &self,
        client: &reqwest::Client,
        cfg: &HomeConfig,
        key: &str,
        id: &str,
        device: Option<&crate::config::Device>,
        retry: &mut RetryState,
    ) -> Resolved<Reading> {
        if !retry.in_cooldown() {
            let req = client.get(format!("{}/api/states/{id}", cfg.url.trim_end_matches('/')));
            let result = get(req, cfg, 64 * 1024).await.and_then(|mut s: State| {
                match device {
                    Some(d) => {
                        if let Some(expected) = &d.measurement {
                            let class = s
                                .attributes
                                .device_class
                                .get_or_insert_with(|| expected.clone());
                            if class != expected {
                                return Err(FetchError::Other("unexpected measurement".into()));
                            }
                        }
                        device_reading(d.group, id, s)
                    }
                    None => parse_reading(key, id, s),
                }
                .ok_or_else(|| FetchError::Other("invalid reading".into()))
            });
            match result {
                Ok(reading) => {
                    retry.record_success();
                    return Resolved::Fresh(reading);
                }
                Err(e) => {
                    failure(key, &e);
                    retry.record_failure(e.retry_after());
                }
            }
        }
        self.snapshot
            .read()
            .await
            .as_ref()
            .and_then(|s| s.readings.get(key))
            .cloned()
            .map_or(Resolved::Unavailable, Resolved::Stale)
    }

    pub async fn poll(&self, client: &reqwest::Client, cfg: &HomeConfig) {
        let mut retries = BTreeMap::new();
        let targets: Vec<_> = cfg.targets().collect();
        loop {
            for (key, id, group) in &targets {
                let key = key.as_str();
                let retry = retries.entry(key).or_insert_with(retry_policy);
                let _guard = if group.is_some_and(|d| d.group == DeviceGroup::Lighting) {
                    Some(self.lock_light(key).await)
                } else {
                    None
                };
                self.refresh_entity(client, cfg, key, id, *group, retry)
                    .await;
            }
            tokio::time::sleep(Duration::from_secs(cfg.refresh_secs)).await;
        }
    }

    async fn refresh_entity(
        &self,
        client: &reqwest::Client,
        cfg: &HomeConfig,
        key: &str,
        id: &str,
        device: Option<&crate::config::Device>,
        retry: &mut RetryState,
    ) {
        let (value, status) = self
            .resolve(client, cfg, key, id, device, retry)
            .await
            .into_parts();
        let mut guard = self.snapshot.write().await;
        let snap = guard.get_or_insert_with(Snapshot::default);
        snap.sources.insert(key.into(), id.into());
        snap.attempted.insert(key.into());
        if let Some(mut reading) = value {
            reading.status = status;
            snap.readings.insert(key.into(), reading);
            if status == Status::Fresh {
                snap.updated_at = Some(Utc::now())
            }
        }
    }
    async fn history(
        &self,
        client: &reqwest::Client,
        cfg: &HomeConfig,
        now: DateTime<Utc>,
    ) -> Result<(), FetchError> {
        // Only closed UTC five-minute buckets. Re-read one bucket for late commits.
        let end = now.timestamp().div_euclid(300) * 300;
        let cutoff = end - cfg.history_hours * 3600;
        let start = self
            .snapshot
            .read()
            .await
            .as_ref()
            .filter(|s| !s.history.is_empty())
            .and_then(|s| s.history_at)
            .map(|t| t.timestamp().div_euclid(300) * 300 - 300)
            .filter(|&t| t < end)
            .unwrap_or(cutoff)
            .max(cutoff);
        let stamp = |t| {
            DateTime::from_timestamp(t, 0)
                .unwrap()
                .to_rfc3339_opts(SecondsFormat::Secs, true)
        };
        let req = client
            .get(format!(
                "{}/api/history/period/{}",
                cfg.url.trim_end_matches('/'),
                stamp(start)
            ))
            .query(&[
                ("filter_entity_id", cfg.co2.as_str()),
                ("end_time", &stamp(end)),
                ("minimal_response", "1"),
                ("no_attributes", "1"),
            ]);
        let groups: Vec<Vec<Change>> = match get(req, cfg, 2 * 1024 * 1024).await {
            Ok(groups) => groups,
            Err(e) => {
                let mut guard = self.snapshot.write().await;
                let snap = guard.get_or_insert_with(Snapshot::default);
                snap.history_outcome = HistoryOutcome::Failed;
                let cached = snap
                    .history
                    .iter()
                    .filter(|p| (cutoff..end).contains(&p.time))
                    .count();
                eprintln!("provider=history outcome=failed cached={cached}");
                return Err(e);
            }
        };
        let points = aggregate(groups.into_iter().next().unwrap_or_default(), start, end);
        let mut guard = self.snapshot.write().await;
        let snap = guard.get_or_insert_with(Snapshot::default);
        snap.sources.insert("co2".into(), cfg.co2.clone());
        let count = points.len();
        let mut merged: BTreeMap<_, _> = snap
            .history
            .drain(..)
            .filter(|p| (cutoff..end).contains(&p.time))
            .map(|p| (p.time, p))
            .collect();
        for p in points {
            merged.insert(p.time, p);
        }
        snap.history = merged.into_values().collect();
        let outcome = if count == 0 {
            HistoryOutcome::Empty
        } else {
            snap.history_at = Some(now);
            HistoryOutcome::Success
        };
        snap.history_outcome = outcome;
        let total = snap.history.len();
        let chart = match total {
            0 => "no_samples",
            1 => "insufficient",
            _ => "ready",
        };
        eprintln!(
            "provider=history outcome={outcome:?} received={count} points={total} chart={chart}"
        );
        snap.history_hours = cfg.history_hours;
        Ok(())
    }

    pub async fn poll_history(&self, client: &reqwest::Client, cfg: &HomeConfig) {
        if cfg.co2.is_empty() || cfg.history_hours == 0 {
            return;
        }
        let mut retry = retry_policy();
        loop {
            if !retry.in_cooldown() {
                match self.history(client, cfg, Utc::now()).await {
                    Ok(()) => retry.record_success(),
                    Err(e) => {
                        failure("history", &e);
                        retry.record_failure(e.retry_after());
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    }

    pub async fn build_home_section(&self, cfg: &HomeConfig, now: DateTime<Utc>) -> HomeSection {
        let mut snap = self.last_good().await.unwrap_or_default();
        let mut status = Status::Fresh;
        for (key, _, _) in cfg.targets() {
            let part = if let Some(r) = snap.readings.get_mut(&key) {
                if !r.current(now, cfg.stale_secs) {
                    r.status = Status::Stale;
                }
                r.status
            } else {
                Status::Unavailable
            };
            status = worst_status(status, part);
        }
        let cutoff = now.timestamp().div_euclid(300) * 300 - cfg.history_hours * 3600;
        snap.history
            .retain(|p| p.time >= cutoff && p.time <= now.timestamp());
        let history_outcome = snap.history_outcome;
        let history_status = if snap.history.is_empty() {
            Status::Unavailable
        } else if history_outcome != HistoryOutcome::Success
            || snap
                .history
                .last()
                .is_some_and(|p| now.timestamp() - p.time > 900)
            || snap
                .history_at
                .is_none_or(|t| (now - t).num_seconds() > 600)
        {
            Status::Stale
        } else {
            Status::Fresh
        };
        let enabled: Vec<_> = cfg.entities().map(|(key, _)| key).collect();
        let pending = enabled
            .iter()
            .copied()
            .filter(|key| !snap.attempted.contains(*key) && !snap.readings.contains_key(*key))
            .collect();
        let devices = cfg
            .active_devices()
            .map(|(key, d)| {
                let reading = snap.readings.remove(&key);
                DeviceView {
                    control: None,
                    pending: reading.is_none() && !snap.attempted.contains(&key),
                    group: d.group,
                    label: d.label.clone(),
                    status: reading.as_ref().map_or(Status::Unavailable, |r| r.status),
                    reading,
                }
            })
            .collect();
        HomeSection {
            devices,
            enabled,
            pending,
            history_outcome,
            status,
            updated_at: snap.updated_at,
            readings: snap.readings,
            history: snap.history,
            history_hours: if cfg.co2.is_empty() {
                0
            } else {
                cfg.history_hours
            },
            history_status,
        }
    }
}

fn retry_policy() -> RetryState {
    RetryState::new(Duration::from_secs(30), Duration::from_secs(1800), 0.25)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get as route, Router};
    use serde_json::json;

    #[test]
    fn normalize_only_mapped_values() {
        let cfg = HomeConfig {
            co2: "sensor.example_co2".into(),
            weather: "weather.home".into(),
            ..Default::default()
        };
        for bad in ["unknown", "unavailable", "NaN", "-2", "infinity", ""] {
            let state = serde_json::from_value(
                json!({"entity_id":cfg.co2,"state":bad,"last_updated":Utc::now()}),
            )
            .unwrap();
            assert!(parse_reading("co2", &cfg.co2, state).is_none());
        }
        let state = serde_json::from_value(
            json!({"entity_id":cfg.weather,"state":"sunny","last_updated":Utc::now(),
            "attributes":{"temperature":68,"temperature_unit":"°F","latitude":47.49}}),
        )
        .unwrap();
        let reading = parse_reading("weather", &cfg.weather, state).unwrap();
        assert_eq!(reading.value, "20");
        assert_eq!(reading.condition.as_deref(), Some("sunny"));
        assert!(!serde_json::to_string(&reading)
            .unwrap()
            .contains("latitude"));
    }

    #[tokio::test]
    async fn errors_timeout_and_stale_fallback() {
        let app = Router::new()
            .route(
                "/api/states/{id}",
                route(|| async { axum::http::StatusCode::UNAUTHORIZED }),
            )
            .route(
                "/slow",
                route(|| async {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = HomeConfig {
            url: format!("http://{}", listener.local_addr().unwrap()),
            token: Some("fixture".into()),
            co2: "sensor.example_co2".into(),
            ..Default::default()
        };
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let get_url = |path: &str| client.get(format!("{}{path}", cfg.url));
        assert!(matches!(
            get::<State>(get_url("/missing"), &cfg, 100).await,
            Err(FetchError::Http {
                status: reqwest::StatusCode::NOT_FOUND,
                ..
            })
        ));
        assert!(matches!(
            get::<State>(get_url("/api/states/test"), &cfg, 100).await,
            Err(FetchError::Http {
                status: reqwest::StatusCode::UNAUTHORIZED,
                ..
            })
        ));
        assert!(
            matches!(get::<State>(get_url("/slow").timeout(Duration::from_millis(50)),&cfg,100).await,Err(FetchError::Network(e)) if e.is_timeout())
        );
        let cache = HomeCache::default();
        let mut retry = retry_policy();
        assert!(matches!(
            cache
                .resolve(&client, &cfg, "co2", &cfg.co2, None, &mut retry)
                .await,
            Resolved::Unavailable
        ));
        let now = Utc::now();
        let mut snap = Snapshot::default();
        snap.sources.insert("co2".into(), cfg.co2.clone());
        snap.readings.insert(
            "co2".into(),
            Reading {
                light: None,
                value: "820".into(),
                unit: "ppm".into(),
                condition: None,
                updated_at: now,
                status: Status::Fresh,
            },
        );
        *cache.snapshot.write().await = Some(snap);
        let section = cache
            .build_home_section(&cfg, now + chrono::Duration::hours(1))
            .await;
        assert_eq!(section.readings["co2"].status, Status::Stale);
        assert!(matches!(
            cache
                .resolve(&client, &cfg, "co2", &cfg.co2, None, &mut retry_policy())
                .await,
            Resolved::Stale(_)
        ));
    }

    #[tokio::test]
    async fn scoped_history_aggregates_and_keeps_gaps() {
        let now = DateTime::parse_from_rfc3339("2026-10-25T02:00:00Z")
            .unwrap()
            .to_utc();
        let cfg = HomeConfig {
            co2: "sensor.example_co2".into(),
            weather: "weather.home".into(),
            ..Default::default()
        };
        let id = cfg.co2.clone();
        let app = Router::new().route(
            "/api/history/period/{time}",
            route(move |req: axum::extract::Request| async move {
                assert_eq!(req.headers()["authorization"], "Bearer fixture");
                let query = req.uri().query().unwrap();
                assert!(query.contains(&format!("filter_entity_id={id}&")));
                assert!(!query.contains("skip_initial_state"));
                assert!(query.contains("minimal_response=1&no_attributes=1"));
                axum::Json(json!([[
                    {"last_changed":"2026-10-25T00:01:00Z","state":"900"},
                    {"last_changed":"2026-10-25T00:04:59Z","state":"1100"},
                    {"last_changed":"2026-10-25T00:05:00Z","state":"unknown"},
                    {"last_changed":"2026-10-25T01:01:00Z","state":"1500"},
                    {"last_changed":"2026-10-25T02:00:00Z","state":"2000"}
                ]]))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = HomeConfig {
            url: format!("http://{}", listener.local_addr().unwrap()),
            token: Some("fixture".into()),
            ..cfg
        };
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let cache = HomeCache::default();
        cache
            .history(&reqwest::Client::new(), &cfg, now)
            .await
            .unwrap();
        let h = cache.build_home_section(&cfg, now).await;
        assert_eq!(h.history_status, Status::Fresh);
        assert_eq!(h.history.len(), 13);
        assert!((h.history[0].ppm - (900. + 200. / 240.)).abs() < 0.001);
        assert_eq!(h.history[1].time - h.history[0].time, 3600);
        let changed = HomeConfig {
            co2: cfg.living_temperature.clone(),
            ..cfg
        };
        let restored = HomeCache::default();
        restored
            .seed(cache.last_good().await.unwrap(), &changed)
            .await;
        assert!(restored
            .build_home_section(&changed, now)
            .await
            .history
            .is_empty());
    }

    #[tokio::test]
    async fn history_restart_overlap_empty_failure_and_recovery() {
        use axum::http::StatusCode;
        use std::collections::VecDeque;
        let now = DateTime::from_timestamp(1800000000, 0).unwrap();
        let change = |offset: i64, state: &str| json!({"last_changed":now+chrono::Duration::seconds(offset),"state":state});
        let responses = std::sync::Arc::new(std::sync::Mutex::new(VecDeque::from([
            Some(json!([])),
            Some(json!([[change(-300, "800")]])),
            Some(json!([[change(0, "900")]])),
            Some(json!([[change(0, "950")]])),
            Some(json!([[]])),
            None,
            Some(json!([[change(300, "unavailable"), change(900, "1000")]])),
        ])));
        let app = Router::new().route(
            "/api/history/period/{time}",
            route(move || async move {
                responses
                    .lock()
                    .unwrap()
                    .pop_front()
                    .unwrap()
                    .map(axum::Json)
                    .ok_or(StatusCode::SERVICE_UNAVAILABLE)
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = HomeConfig {
            co2: "sensor.fixture".into(),
            url: format!("http://{}", listener.local_addr().unwrap()),
            ..Default::default()
        };
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let cache = HomeCache::default();
        let cold = cache.build_home_section(&cfg, now).await;
        assert_eq!(cold.pending, cold.enabled);
        assert_eq!(cold.history_outcome, HistoryOutcome::Loading);
        cache.history(&client, &cfg, now).await.unwrap();
        assert_eq!(
            cache.build_home_section(&cfg, now).await.history_outcome,
            HistoryOutcome::Empty
        );
        cache.history(&client, &cfg, now).await.unwrap();
        assert_eq!(cache.build_home_section(&cfg, now).await.history.len(), 1);
        let later = now + chrono::Duration::minutes(5);
        for expected in [900., 950.] {
            cache.history(&client, &cfg, later).await.unwrap();
            let h = cache.build_home_section(&cfg, later).await;
            assert_eq!(h.history.len(), 2);
            assert_eq!(h.history[1].ppm, expected);
        }
        let restored = HomeCache::default();
        restored.seed(cache.last_good().await.unwrap(), &cfg).await;
        assert_eq!(
            restored
                .build_home_section(&cfg, later)
                .await
                .history_status,
            Status::Stale
        );
        let end = now + chrono::Duration::minutes(20);
        for success in [true, false] {
            assert_eq!(restored.history(&client, &cfg, end).await.is_ok(), success);
            let h = restored.build_home_section(&cfg, end).await;
            assert_eq!(h.history.len(), 2);
            assert_eq!(h.history_status, Status::Stale);
            assert_eq!(restored.last_good().await.unwrap().history_at, Some(later));
        }
        restored.history(&client, &cfg, end).await.unwrap();
        let h = restored.build_home_section(&cfg, end).await;
        assert_eq!(h.history.len(), 3);
        assert_eq!(h.history_status, Status::Fresh);
    }

    #[test]
    fn stable_initial_state_covers_window_only_until_unknown() {
        let changes = [(-60, "820"), (7200, "unknown"), (7500, "unavailable")]
            .into_iter()
            .map(|(t, v)| Change {
                last_changed: DateTime::from_timestamp(t, 0).unwrap(),
                state: v.into(),
            })
            .collect();
        let points = aggregate(changes, 0, 10800);
        assert_eq!(points.len(), 24);
        assert!(points.iter().all(|p| p.ppm == 820. && p.time < 7200));
    }

    #[test]
    fn device_options_are_opt_in_and_scoped() {
        let mut cfg: crate::config::Config = toml::from_str(
            r#"
        [home_assistant]
        devices=[{group="lighting",label="Lamp",entity_id="light.fixture"}]
        "#,
        )
        .unwrap();
        assert_eq!(cfg.home_assistant.targets().count(), 0);
        cfg.home_assistant
            .enabled_groups
            .push(DeviceGroup::Lighting);
        cfg.validate().unwrap();
        assert_eq!(cfg.home_assistant.targets().count(), 1);
        for id in ["light.", "light.a/b", "light.a?x", "sensor.a", "light.a,b"] {
            cfg.home_assistant.devices[0].entity_id = id.into();
            assert!(cfg.validate().is_err());
        }
        cfg.home_assistant.devices[0].entity_id = "light.fixture".into();
        cfg.home_assistant
            .devices
            .push(cfg.home_assistant.devices[0].clone());
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn device_units_domains_and_statuses() {
        use DeviceGroup::*;
        let read = |g, id: &str, value: &str, attrs: serde_json::Value| {
            let state = serde_json::from_value(
                json!({"entity_id":id,"state":value,"attributes":attrs,"last_updated":Utc::now()}),
            )
            .unwrap();
            device_reading(g, id, state).map(|r| format!("{}{}", r.value, r.unit))
        };
        for (g, id, value, attrs, expected) in [
            (
                Indoor,
                "sensor.a",
                "68",
                json!({"unit_of_measurement":"°F"}),
                "20°C",
            ),
            (
                AirQuality,
                "sensor.a",
                "12",
                json!({"unit_of_measurement":"µg/m³"}),
                "12µg/m³",
            ),
            (
                Electricity,
                "sensor.a",
                "1.20",
                json!({"unit_of_measurement":"kWh"}),
                "1.2kWh",
            ),
            (
                Lighting,
                "light.a",
                "on",
                json!({"brightness":128}),
                "On · 50%",
            ),
            (Lighting, "light.a", "off", json!({"brightness":255}), "Off"),
            (Lighting, "light.a", "on", json!({"brightness":999}), "On"),
            (Purifier, "fan.a", "on", json!({}), "On"),
            (Ups, "sensor.a", "On Battery", json!({}), "On Battery"),
            (Diagnostics, "binary_sensor.a", "off", json!({}), "Off"),
            (
                Diagnostics,
                "binary_sensor.a",
                "off",
                json!({"device_class":"connectivity"}),
                "Disconnected",
            ),
            (
                Diagnostics,
                "binary_sensor.a",
                "on",
                json!({"device_class":"connectivity"}),
                "Connected",
            ),
            (
                Diagnostics,
                "sensor.a",
                "88",
                json!({"device_class":"battery","unit_of_measurement":"%"}),
                "88%",
            ),
            (
                Diagnostics,
                "sensor.a",
                "12.5",
                json!({"device_class":"voltage","unit_of_measurement":"V"}),
                "12.5V",
            ),
            (
                Indoor,
                "sensor.a",
                "46",
                json!({"device_class":"humidity","unit_of_measurement":"%"}),
                "46%",
            ),
            (
                AirQuality,
                "sensor.a",
                "800",
                json!({"device_class":"carbon_dioxide","unit_of_measurement":"ppm"}),
                "800ppm",
            ),
            (
                Electricity,
                "sensor.a",
                "250",
                json!({"device_class":"power","unit_of_measurement":"W"}),
                "250W",
            ),
            (
                Electricity,
                "sensor.a",
                "230.1",
                json!({"device_class":"voltage","unit_of_measurement":"V"}),
                "230.1V",
            ),
            (Lighting, "light.a", "on", json!({}), "On"),
        ] {
            assert_eq!(read(g, id, value, attrs).as_deref(), Some(expected))
        }
        assert!(read(
            Electricity,
            "sensor.a",
            "230",
            json!({"device_class":"power","unit_of_measurement":"V"})
        )
        .is_none());
        for (g, value, unit) in [
            (Indoor, "101", "%"),
            (Electricity, "24", "V"),
            (AirQuality, "NaN", "ppm"),
            (Ups, "unavailable", ""),
            (Diagnostics, "private", ""),
        ] {
            assert!(read(g, "sensor.a", value, json!({"unit_of_measurement":unit})).is_none());
        }
    }

    #[tokio::test]
    async fn device_poll_is_allowlisted_and_restores_only_matching_sources() {
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = calls.clone();
        let app=Router::new().route("/api/states/{id}",route(move |axum::extract::Path(id):axum::extract::Path<String>|{
            let seen=seen.clone();
            async move {
                let mut calls=seen.lock().unwrap();
                calls.push(id.clone());
                if calls.len()==1 {return Err(axum::http::StatusCode::NOT_FOUND)}
                Ok(axum::Json(json!({"entity_id":id,"state":"22","last_updated":Utc::now(),"attributes":{"unit_of_measurement":"°C","latitude":1}})))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut cfg: HomeConfig = serde_json::from_value(
            json!({"enabled":true,"enabled_groups":["indoor"],"devices":[
                {"entity_id":"sensor.a","label":"A","group":"indoor","measurement":"temperature"},
                {"entity_id":"sensor.b","label":"B","group":"indoor"},
                {"entity_id":"light.a","label":"C","group":"lighting"}
            ]}),
        )
        .unwrap();
        cfg.url = format!("http://{}", listener.local_addr().unwrap());
        cfg.token = Some("fixture".into());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let cache = HomeCache::default();
        let client = reqwest::Client::new();
        tokio::select! {
            _=cache.poll(&client,&cfg)=>panic!("poll exited"),
            _=tokio::time::sleep(Duration::from_secs(3))=>panic!("poll timed out"),
            _=async {while cache.last_good().await.is_none_or(|s|s.sources.len()<2){tokio::time::sleep(Duration::from_millis(5)).await}}=>{}
        }
        assert_eq!(*calls.lock().unwrap(), ["sensor.a", "sensor.b"]);
        let cold = HomeCache::default()
            .build_home_section(&cfg, Utc::now())
            .await;
        assert!(cold.devices.iter().all(|d| d.pending));
        let section = cache.build_home_section(&cfg, Utc::now()).await;
        assert_eq!(section.devices[0].status, Status::Unavailable);
        assert_eq!(section.devices[1].status, Status::Fresh);
        let wire = serde_json::to_string(&section).unwrap();
        assert!(
            !wire.contains("sensor.") && !wire.contains("latitude") && section.readings.is_empty()
        );
        assert!(!section.devices[0].pending);
        tokio::select! {
            _=cache.poll(&client,&cfg)=>panic!("poll exited"),
            _=tokio::time::sleep(Duration::from_secs(3))=>panic!("recovery timed out"),
            _=async {while cache.last_good().await.unwrap().readings.len()<2 {tokio::time::sleep(Duration::from_millis(5)).await}}=>{}
        }
        assert_eq!(
            cache.build_home_section(&cfg, Utc::now()).await.status,
            Status::Fresh
        );
        let snap = cache.last_good().await.unwrap();
        let restored = HomeCache::default();
        restored.seed(snap.clone(), &cfg).await;
        assert_eq!(
            restored.build_home_section(&cfg, Utc::now()).await.devices[1].status,
            Status::Stale
        );
        cfg.devices[1].entity_id = "sensor.c".into();
        restored.seed(snap, &cfg).await;
        assert_eq!(
            restored.build_home_section(&cfg, Utc::now()).await.devices[1].status,
            Status::Unavailable
        );
    }
}
