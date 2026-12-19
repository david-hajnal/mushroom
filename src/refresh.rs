//! One independent single-flight loop per upstream, independent of browser polls.
use std::{collections::BTreeMap, future::Future, sync::Arc, time::Duration};

use chrono::Utc;
use tokio::sync::RwLock;

use crate::{
    api::{now_utc, Status},
    calendar::{CalDavClient, CalendarCache},
    config::Config,
    home::HomeCache,
    news::NewsCache,
    persistence::{self, DashboardSnapshot, WeatherData},
    transit::TransitCache,
    weather::WeatherCache,
};

#[derive(Clone, Default)]
pub struct Refresh {
    pub status: BTreeMap<&'static str, Status>,
    pub updated: BTreeMap<String, String>,
}

impl Refresh {
    pub fn status(&self, key: &str) -> Status {
        self.status.get(key).copied().unwrap_or(Status::Unavailable)
    }
    pub fn timestamp(&self, key: &str) -> String {
        self.updated.get(key).cloned().unwrap_or_default()
    }
}

pub struct AppState {
    pub config: Config,
    pub weather: WeatherCache,
    pub calendar: CalendarCache,
    pub news: NewsCache,
    pub transit: TransitCache,
    pub home: HomeCache,
    pub refresh: RwLock<Refresh>,
}

impl AppState {
    pub async fn new(config: Config) -> Arc<Self> {
        let state = Arc::new(Self {
            config,
            weather: WeatherCache::new(),
            news: NewsCache::new(),
            calendar: CalendarCache::new(),
            transit: TransitCache::new(),
            home: HomeCache::default(),
            refresh: RwLock::default(),
        });
        let cfg = &state.config;
        if let Some(snap) = persistence::load(cfg.snapshot_path.as_ref()) {
            let mut meta = state.refresh.write().await;
            let mut restored = |key: &'static str| {
                meta.status.insert(key, Status::Stale);
                meta.updated.insert(
                    key.into(),
                    snap.updated.get(key).unwrap_or(&snap.saved_at).clone(),
                );
            };
            if cfg.open_meteo {
                if let Some(w) = snap.weather {
                    if let Some(f) = w.forecast {
                        state.weather.seed_forecast(f).await;
                        restored("forecast")
                    }
                    if let Some(a) = w.aqi {
                        state.weather.seed_aqi(a).await;
                        restored("aqi")
                    }
                }
            }
            if !cfg.news.feeds.is_empty() {
                if let Some(n) = snap.news {
                    state.news.seed(n).await;
                    restored("news")
                }
            }
            if cfg.calendar.enabled && snap.calendar_scope == Some(calendar_scope(cfg)) {
                if let Some(events) = snap.calendar {
                    state.calendar.seed(events).await;
                    state.calendar.seed_calendars(snap.calendars).await;
                    restored("calendar");
                }
            }
            if cfg.transit.enabled {
                if let Some(t) = snap.transit {
                    state.transit.seed(t).await;
                    restored("transit")
                }
            }
            if cfg.home_assistant.enabled {
                if let Some(home) = snap.home {
                    state.home.seed(home, &cfg.home_assistant).await
                }
            }
        }
        state
    }

    pub async fn snapshot(&self) -> DashboardSnapshot {
        let forecast = self.weather.last_good_forecast().await;
        let aqi = self.weather.last_good_aqi().await;
        let mut calendar = self.calendar.last_good().await;
        let mut calendars = self.calendar.calendars().await;
        if let Some(events) = &mut calendar {
            crate::api::privacy(events, &mut calendars, self.config.calendar.show_details);
        }
        let mut news = self.news.last_good().await;
        if let Some(items) = &mut news {
            items.truncate(self.config.article_limit)
        }
        DashboardSnapshot {
            saved_at: now_utc(),
            updated: self.refresh.read().await.updated.clone(),
            weather: (forecast.is_some() || aqi.is_some()).then_some(WeatherData { forecast, aqi }),
            calendar,
            calendars,
            calendar_scope: Some(calendar_scope(&self.config)),
            news,
            transit: self.transit.last_good().await,
            home: self.home.last_good().await,
        }
    }

    pub async fn save(&self) {
        let snapshot = self.snapshot().await;
        if snapshot.updated.is_empty() && snapshot.home.is_none() {
            return;
        }
        let path = self.config.snapshot_path.clone();
        if !matches!(
            tokio::task::spawn_blocking(move || persistence::save(path.as_ref(), &snapshot)).await,
            Ok(Ok(()))
        ) {
            eprintln!("provider=snapshot error=write_failed");
        }
    }

    pub async fn run(&self) {
        let cfg = &self.config;
        let timeout = Duration::from_secs(cfg.timeout_secs);
        let client = reqwest::Client::builder()
            .timeout(timeout)
            .build()
            .expect("HTTP client");
        let ha = reqwest::Client::builder()
            .timeout(timeout)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("HA HTTP client");
        let dav = CalDavClient::new(
            cfg.calendar.username.clone(),
            cfg.calendar.app_password.clone(),
            timeout,
        );
        let home = &cfg.home_assistant;
        tokio::join!(
            self.worker(
                "forecast",
                cfg.open_meteo,
                cfg.weather.weather_refresh_secs,
                || async {
                    self.weather
                        .resolve_forecast(&client, &cfg.weather)
                        .await
                        .into_parts()
                        .1
                }
            ),
            self.worker(
                "aqi",
                cfg.open_meteo,
                cfg.weather.aqi_refresh_secs,
                || async {
                    self.weather
                        .resolve_aqi(&client, &cfg.weather)
                        .await
                        .into_parts()
                        .1
                }
            ),
            self.worker(
                "news",
                !cfg.news.feeds.is_empty(),
                cfg.news.news_refresh_secs,
                || async { self.news.resolve(&client, &cfg.news).await.into_parts().1 }
            ),
            self.worker(
                "calendar",
                cfg.calendar.enabled,
                cfg.calendar.refresh_secs,
                || async {
                    self.calendar
                        .resolve(&dav, &cfg.calendar, Utc::now())
                        .await
                        .into_parts()
                        .1
                }
            ),
            self.worker(
                "transit",
                cfg.transit.enabled,
                cfg.transit.refresh_secs,
                || async {
                    self.transit
                        .resolve(&client, &cfg.transit)
                        .await
                        .into_parts()
                        .1
                }
            ),
            async {
                if home.enabled {
                    self.home.poll(&ha, home).await
                }
            },
            async {
                if home.enabled {
                    self.home.poll_history(&ha, home).await
                }
            },
        );
    }

    async fn worker<F: Future<Output = Status>>(
        &self,
        key: &'static str,
        enabled: bool,
        secs: u64,
        fetch: impl Fn() -> F,
    ) {
        if !enabled {
            return;
        }
        loop {
            let status = fetch().await;
            // A partial feed refresh also supplies new headlines.
            let refreshed = status == Status::Fresh
                || (key == "news" && status == Status::Stale && self.news.refreshed().await);
            let mut meta = self.refresh.write().await;
            if meta.status.insert(key, status) != Some(status) {
                eprintln!("provider={key} status={status:?}");
            }
            if refreshed {
                meta.updated.insert(key.into(), now_utc());
            }
            drop(meta);
            let delay = if refreshed { secs } else { secs.min(10) };
            tokio::time::sleep(Duration::from_secs(delay)).await;
        }
    }
}

// Prevent a changed account, selection or privacy policy from serving the old calendar.
fn calendar_scope(cfg: &Config) -> u64 {
    crate::api::identifier((
        &cfg.calendar.url,
        &cfg.calendar.username,
        &cfg.calendar.calendar_names,
        cfg.calendar.show_details,
    ))
}
