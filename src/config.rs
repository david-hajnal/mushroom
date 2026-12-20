//! Configuration loading for the Magic Mirror server.
//!
//! Standalone loads defaults, then TOML and finally environment overrides.
//! App mode uses Supervisor options and pins its proxy, listener and paths.
//! The Rust process receives credentials only from environment variables.

use serde::Deserialize;

/// An error loading or validating configuration.
///
/// Carries a single human-readable, *actionable* message: it names the
/// offending field (or file) and says what to change. The server prints this
/// to stderr and exits non-zero (fail fast) so a misconfiguration is caught at
/// boot rather than silently running on wrong defaults (Slice 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    /// A human-readable, actionable description of the problem.
    pub message: String,
}

impl ConfigError {
    /// Build an error from a message.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Standalone,
    App,
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Period {
    pub name: String,
    pub start: String,
    pub sections: Vec<String>,
}

fn periods() -> Vec<Period> {
    [
        (
            "morning",
            "07:00",
            "weather climate history calendar transit",
        ),
        (
            "daytime",
            "09:00",
            "weather climate calendar transit news energy",
        ),
        (
            "evening",
            "18:00",
            "weather climate history calendar forecast energy",
        ),
        ("night", "20:00", "weather climate"),
    ]
    .into_iter()
    .map(|(name, start, sections)| Period {
        name: name.into(),
        start: start.into(),
        sections: sections.split_whitespace().map(str::to_owned).collect(),
    })
    .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceGroup {
    Indoor,
    AirQuality,
    Electricity,
    Lighting,
    Purifier,
    Ups,
    Diagnostics,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Device {
    pub group: DeviceGroup,
    pub label: String,
    pub entity_id: String,
    #[serde(default)]
    pub measurement: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub enabled: bool,
    pub lighting: bool,
    pub auto_close_secs: u64,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            enabled: false,
            lighting: false,
            auto_close_secs: 15,
        }
    }
}
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct HomeConfig {
    pub controls: Controls,
    pub enabled_groups: Vec<DeviceGroup>,
    pub devices: Vec<Device>,
    pub enabled: bool,
    pub url: String,
    #[serde(skip)]
    pub token: Option<String>,
    pub refresh_secs: u64,
    pub stale_secs: i64,
    pub history_hours: i64,
    pub energy_enabled: bool,
    pub weather_enabled: bool,
    pub living_temperature: String,
    pub living_humidity: String,
    pub co2: String,
    pub air_quality: String,
    #[serde(alias = "homeros_temperature")]
    pub second_room_temperature: String,
    #[serde(alias = "homeros_humidity")]
    pub second_room_humidity: String,
    pub power: String,
    pub energy: String,
    pub weather: String,
}

impl Default for HomeConfig {
    fn default() -> Self {
        Self {
            controls: Controls::default(),
            enabled_groups: vec![],
            devices: vec![],
            enabled: false,
            url: String::new(),
            token: None,
            refresh_secs: 60,
            stale_secs: 1800,
            history_hours: 24,
            energy_enabled: false,
            weather_enabled: false,
            living_temperature: String::new(),
            living_humidity: String::new(),
            co2: String::new(),
            air_quality: String::new(),
            second_room_temperature: String::new(),
            second_room_humidity: String::new(),
            power: String::new(),
            energy: String::new(),
            weather: String::new(),
        }
    }
}

impl HomeConfig {
    pub fn active_devices(&self) -> impl Iterator<Item = (String, &Device)> {
        self.devices
            .iter()
            .enumerate()
            .filter(|(_, d)| self.enabled_groups.contains(&d.group))
            .map(|(i, d)| {
                (
                    format!(
                        "device_{:?}_{i}_{}",
                        d.group,
                        d.measurement.as_deref().unwrap_or("auto")
                    ),
                    d,
                )
            })
    }

    pub fn targets(&self) -> impl Iterator<Item = (String, &str, Option<&Device>)> {
        self.entities()
            .map(|(k, id)| (k.to_owned(), id, None))
            .chain(
                self.active_devices()
                    .map(|(k, d)| (k, d.entity_id.as_str(), Some(d))),
            )
    }

    fn validate_devices(&self) -> Result<(), ConfigError> {
        use DeviceGroup::*;
        if self.devices.len() > 32 {
            return Err(ConfigError::new(
                "home_assistant.devices supports up to 32 entries",
            ));
        }
        let mut ids: std::collections::HashSet<_> = self.entities().map(|(_, id)| id).collect();
        for (i, d) in self.devices.iter().enumerate() {
            let (domain, name) = d.entity_id.split_once('.').unwrap_or_default();
            let allowed = match d.group {
                Lighting => domain == "light",
                Purifier => matches!(domain, "fan" | "switch" | "sensor" | "binary_sensor"),
                Ups | Diagnostics => matches!(domain, "sensor" | "binary_sensor"),
                _ => domain == "sensor",
            };
            let valid_measurement = match d.measurement.as_deref() {
                None => true,
                Some("temperature" | "humidity") => matches!(d.group, Indoor | Diagnostics),
                Some(
                    "carbon_dioxide"
                    | "pm1"
                    | "pm25"
                    | "pm10"
                    | "aqi"
                    | "volatile_organic_compounds"
                    | "volatile_organic_compounds_parts",
                ) => d.group == AirQuality,
                Some("power" | "energy" | "voltage") => d.group == Electricity,
                Some("battery") => matches!(d.group, Ups | Diagnostics | Purifier),
                _ => false,
            };
            if !allowed
                || !valid_measurement
                || (d.measurement.is_some() && domain != "sensor")
                || name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                || !ids.insert(&d.entity_id)
                || d.label.trim().is_empty()
                || d.label.chars().count() > 32
                || d.label.chars().any(char::is_control)
            {
                return Err(ConfigError::new(format!("home_assistant.devices[{i}] needs a compatible measurement, a unique entity_id in a supported domain and a label of 1..32 characters")));
            }
        }
        Ok(())
    }

    pub fn entities(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("living_temperature", &self.living_temperature),
            ("living_humidity", &self.living_humidity),
            ("co2", &self.co2),
            ("air_quality", &self.air_quality),
            ("second_room_temperature", &self.second_room_temperature),
            ("second_room_humidity", &self.second_room_humidity),
            ("power", &self.power),
            ("energy", &self.energy),
            ("weather", &self.weather),
        ]
        .into_iter()
        .filter(|(key, id)| {
            !id.is_empty()
                && match *key {
                    "power" | "energy" => self.energy_enabled,
                    "weather" => self.weather_enabled,
                    _ => true,
                }
        })
        .map(|(key, id)| (key, id.as_str()))
    }
}

fn valid_http(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && u.username().is_empty()
            && u.password().is_none()
            && u.fragment().is_none()
    })
}

fn env_number<T: std::str::FromStr>(key: &str, dest: &mut T) -> Result<(), ConfigError> {
    if let Ok(value) = std::env::var(key) {
        *dest = value
            .parse()
            .map_err(|_| ConfigError::new(format!("invalid numeric value for {key}")))?;
    }
    Ok(())
}

/// Top-level configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(skip)]
    pub mode: Mode,
    pub home_assistant: HomeConfig,
    pub timeout_secs: u64,
    pub snapshot_secs: u64,
    pub open_meteo: bool,
    pub article_limit: usize,
    pub server: ServerConfig,
    pub display: DisplayConfig,
    /// Weather / air-quality provider settings (Open-Meteo).
    pub weather: WeatherConfig,
    /// News provider settings: the RSS/Atom feeds to aggregate (Slice 3).
    pub news: NewsConfig,
    /// Calendar provider settings: the CalDAV server to read from (Slice 5).
    pub calendar: CalendarConfig,
    /// Transit provider settings: the BKK FUTÁR stops to read from (Slice 4).
    pub transit: TransitConfig,
    /// Directory (relative to the working directory or absolute) that holds
    /// the static frontend: `index.html` plus `assets/`.
    pub static_dir: String,
    /// Path (relative to the working directory or absolute) of the persisted
    /// last-good snapshot (Slice 6 restart recovery). Written after each
    /// successful fetch and loaded on startup to seed the caches.
    pub snapshot_path: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    /// Socket address to bind, e.g. `127.0.0.1:3000`.
    pub bind: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub pixel_art: PixelArt,
    pub periods: Vec<Period>,
    /// IANA timezone used to stamp the dashboard payload, e.g. `Europe/Budapest`.
    pub timezone: String,
    /// BCP-47 locale for the frontend, e.g. `hu-HU`.
    pub locale: String,
}

/// Weather / air-quality provider settings.
///
/// The location is config-driven (acceptance criterion for Slice 2) and the
/// two refresh intervals are independently configurable (weather vs. AQI).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct WeatherConfig {
    /// Latitude of the mirror's location (WGS-84 decimal degrees).
    pub lat: f64,
    /// Longitude of the mirror's location (WGS-84 decimal degrees).
    pub lon: f64,
    /// How often the weather (forecast) data is considered fresh, in seconds.
    /// Default 900 s = 15 min (architecture doc cadence).
    pub weather_refresh_secs: u64,
    /// How often the air-quality (AQI) data is considered fresh, in seconds.
    /// Default 3600 s = 60 min (architecture doc cadence).
    pub aqi_refresh_secs: u64,
    /// Base URL of the Open-Meteo forecast API. Overridable for tests /
    /// self-hosted mirrors of the API.
    pub forecast_base_url: String,
    /// Base URL of the Open-Meteo air-quality API.
    pub air_quality_base_url: String,
}

/// A single RSS/Atom feed to aggregate (Slice 3).
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
#[derive(Default)]
pub struct FeedConfig {
    /// URL of the RSS/Atom feed.
    pub url: String,
    /// Human-readable source label shown in the frontend. If empty, the host
    /// of the feed URL is used as the source.
    pub name: String,
}

/// News provider settings (Slice 3).
///
/// The list of feeds is config-driven (acceptance criterion: "the news
/// section is populated from configured RSS/Atom feeds") and the refresh
/// interval is independently configurable (acceptance criterion: "the news
/// refresh interval is independently configurable").
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct NewsConfig {
    /// RSS/Atom feeds to aggregate. Empty = no feeds configured (the news
    /// section reports `unavailable`).
    pub feeds: Vec<FeedConfig>,
    /// How often the news data is considered fresh, in seconds.
    /// Default 900 s = 15 min (architecture doc cadence).
    pub news_refresh_secs: u64,
}

impl Default for NewsConfig {
    fn default() -> Self {
        Self {
            feeds: Vec::new(),
            news_refresh_secs: 900,
        }
    }
}

/// Calendar provider settings (Slice 5).
///
/// The CalDAV server is config-driven (acceptance criterion: "CalDAV
/// discovery … resolves the calendar home for the configured server") and the
/// refresh interval is independently configurable (acceptance criterion: "the
/// calendar refresh interval is independently configurable").
///
/// The app-specific password is a *secret*: it is read only from the
/// `MIRROR_CALDAV_APP_PASSWORD` environment variable (acceptance criterion:
/// "the CalDAV app password is read only from the MIRROR_CALDAV_APP_PASSWORD
/// environment variable"). It is `#[serde(skip)]` so a config file can never
/// supply it, and it is never serialized into API JSON or logs.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CalendarConfig {
    pub show_details: bool,
    /// Whether the calendar section is enabled. When disabled (the default),
    /// the dashboard returns an empty unavailable calendar.
    pub enabled: bool,
    /// CalDAV server base URL (discovery entry point), e.g.
    /// `https://caldav.icloud.com/`. Discovery follows server-provided
    /// principal / calendar-home URLs rather than constructing brittle paths.
    pub url: String,
    /// CalDAV account identifier (username), e.g. an Apple ID.
    pub username: String,
    /// Names of the calendars to display, resolved through discovery. Empty
    /// = every calendar under the discovered calendar home.
    pub calendar_names: Vec<String>,
    /// How often the calendar data is considered fresh, in seconds.
    /// Default 300 s = 5 min (spec §8 calendar cadence).
    pub refresh_secs: u64,
    /// Rolling query and display window in 24-hour days from now.
    /// Default 7 (168 hours); overridden by MIRROR_CALENDAR_LOOKAHEAD_DAYS.
    pub lookahead_days: u32,
    /// App-specific password. Populated only from the
    /// `MIRROR_CALDAV_APP_PASSWORD` environment variable by `Config::load`;
    /// never deserialized from the config file.
    #[serde(skip)]
    pub app_password: Option<String>,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            show_details: false,
            url: "https://caldav.icloud.com/".to_string(),
            username: String::new(),
            calendar_names: Vec::new(),
            refresh_secs: 300,
            lookahead_days: 7,
            app_password: None,
        }
    }
}

/// Transit provider settings (Slice 4).
///
/// The transit section is populated from the BKK FUTÁR
/// `arrivals-and-departures-for-stop` endpoint for the configured stops
/// (acceptance criterion: "the transit section is populated from the BKK FUTÁR
/// API for configured stops") and the refresh interval is independently
/// configurable (acceptance criterion: "the transit refresh interval is
/// independently configurable").
///
/// The BKK API key is a *secret*: it is read only from the `MIRROR_BKK_API_KEY`
/// environment variable (acceptance criterion: "the BKK API key is read only
/// from the MIRROR_BKK_API_KEY environment variable"). It is `#[serde(skip)]`
/// so a config file can never supply it, and it is never serialized into API
/// JSON or logs.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct TransitConfig {
    /// Whether the transit section is enabled. When disabled (the default),
    /// the dashboard returns an empty unavailable transit section.
    pub enabled: bool,
    /// BKK FUTÁR stop IDs to show departures for (e.g.
    /// `BKK:9210001:1`). Empty = no stops configured (the section reports
    /// `unavailable` when enabled).
    pub stops: Vec<String>,
    /// Route short-names to keep (e.g. `["4", "6", "8"]`). Empty = every route
    /// at the configured stops (acceptance criterion: "route … filtering").
    pub routes: Vec<String>,
    /// Departure horizon in minutes: only departures within this many minutes
    /// of now are shown (acceptance criterion: "… walking-time filtering").
    /// Default 30.
    pub walking_minutes: u32,
    /// How often the transit data is considered fresh, in seconds.
    /// Default 30 s (spec §8 transit cadence).
    pub refresh_secs: u64,
    /// Base URL of the BKK FUTÁR OTP `where` API. Overridable for tests /
    /// self-hosted mirrors of the API.
    pub base_url: String,
    /// BKK API key. Populated only from the `MIRROR_BKK_API_KEY` environment
    /// variable by `Config::load`; never deserialized from the config file.
    #[serde(skip)]
    pub api_key: Option<String>,
}

impl Default for TransitConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            stops: Vec::new(),
            routes: Vec::new(),
            walking_minutes: 30,
            refresh_secs: 30,
            base_url: "https://futar.bkk.hu/api/query/v1/ws/otp/api/where/".to_string(),
            api_key: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mode: Mode::default(),
            home_assistant: HomeConfig::default(),
            timeout_secs: 5,
            snapshot_secs: 120,
            open_meteo: true,
            article_limit: 12,
            server: ServerConfig::default(),
            display: DisplayConfig::default(),
            weather: WeatherConfig::default(),
            news: NewsConfig::default(),
            calendar: CalendarConfig::default(),
            transit: TransitConfig::default(),
            static_dir: "static".to_string(),
            snapshot_path: "data/snapshot.json".to_string(),
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            bind: "127.0.0.1:3000".to_string(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PixelArt {
    #[serde(skip_serializing)]
    pub enabled: bool,
    #[serde(skip_serializing)]
    theme: String,
    scenes: Vec<String>,
    fps: u8,
    seasonal: bool,
    start: String,
    end: String,
}
impl Default for PixelArt {
    fn default() -> Self {
        Self {
            enabled: false,
            theme: "christmas".into(),
            scenes: vec!["fireplace".into(), "woods_cabin".into()],
            fps: 8,
            seasonal: true,
            start: "12-01".into(),
            end: "01-06".into(),
        }
    }
}
impl PixelArt {
    fn validate(&self) -> Result<(), ConfigError> {
        if self.theme != "christmas"
            || !(1..=2).contains(&self.scenes.len())
            || self
                .scenes
                .iter()
                .any(|s| !matches!(s.as_str(), "fireplace" | "woods_cabin"))
            || (self.scenes.len() == 2 && self.scenes[0] == self.scenes[1])
        {
            return Err(ConfigError::new("display.pixel_art requires christmas and one or two distinct scenes (fireplace, woods_cabin)"));
        }
        if !(1..=12).contains(&self.fps) {
            return Err(ConfigError::new("display.pixel_art.fps must be 1–12"));
        }
        for date in [&self.start, &self.end] {
            let valid = chrono::NaiveDate::parse_from_str(&format!("2000-{date}"), "%Y-%m-%d")
                .is_ok_and(|d| d.format("%m-%d").to_string() == *date);
            if !valid {
                return Err(ConfigError::new(
                    "display.pixel_art start and end require valid MM-DD dates",
                ));
            }
        }
        Ok(())
    }
}
impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            timezone: "Europe/Budapest".to_string(),
            locale: "en-GB".to_string(),
            periods: periods(),
            pixel_art: PixelArt::default(),
        }
    }
}

impl Default for WeatherConfig {
    fn default() -> Self {
        Self {
            // Budapest (matches the default display timezone).
            lat: 47.4979,
            lon: 19.0402,
            weather_refresh_secs: 900,
            aqi_refresh_secs: 3600,
            forecast_base_url: "https://api.open-meteo.com/v1/forecast".to_string(),
            air_quality_base_url: "https://air-quality-api.open-meteo.com/v1/air-quality"
                .to_string(),
        }
    }
}

impl Config {
    fn isolate_invalid_calendar(&mut self) {
        if self.mode == Mode::App {
            if let Err(reason) = self.check_app_calendar() {
                eprintln!("provider=calendar error=invalid_configuration {reason}");
                // Both the snapshot restore and refresh worker check enabled.
                self.calendar = CalendarConfig {
                    url: String::new(),
                    ..Default::default()
                };
            }
        }
    }

    fn check_app_calendar(&self) -> Result<(), &'static str> {
        let c = &self.calendar;
        if c.refresh_secs == 0 || !(1..=90).contains(&c.lookahead_days) {
            return Err("set calendar.refresh_secs > 0 and calendar.lookahead_days to 1..90");
        }
        if !c.enabled {
            return Ok(());
        }
        if !valid_http(&c.url)
            || c.url.contains(['\\', '?'])
            || c.url.chars().any(char::is_whitespace)
            || !c.url.split_once("://").is_some_and(|(scheme, rest)| {
                scheme.eq_ignore_ascii_case("https")
                    && !rest.starts_with('/')
                    && !rest.split('/').next().unwrap_or_default().contains('@')
            })
        {
            return Err("set calendar.url to an explicit HTTPS server base URL without credentials, query or fragment");
        }
        if c.username.trim().is_empty()
            || c.username.contains(':')
            || c.username.chars().any(char::is_control)
        {
            return Err("set calendar.username to a valid Basic auth account");
        }
        if c.app_password
            .as_deref()
            .is_none_or(|p| p.trim().is_empty())
        {
            return Err("set the caldav_password App option");
        }
        Ok(())
    }

    fn app_options(text: &str) -> Result<Self, ConfigError> {
        let mut options: serde_json::Value = serde_json::from_str(text).map_err(|e| {
            ConfigError::new(format!(
                "invalid /data/options.json at line {}, column {} (check App configuration)",
                e.line(),
                e.column()
            ))
        })?;
        // Parse calendar separately so malformed settings cannot stop other providers.
        let calendar = options
            .as_object_mut()
            .and_then(|map| map.remove("calendar"));
        let mut cfg: Self = serde_json::from_value(options)
            .map_err(|_| ConfigError::new("invalid App options (check field types)"))?;
        cfg.calendar.url.clear();
        if let Some(mut calendar) = calendar {
            // Never inherit the standalone iCloud default, even on upgrades.
            if let Some(map) = calendar.as_object_mut() {
                map.entry("url").or_insert_with(|| "".into());
            }
            match serde_json::from_value(calendar) {
                Ok(settings) => cfg.calendar = settings,
                Err(_) => {
                    eprintln!("provider=calendar error=invalid_options check calendar field types")
                }
            }
        }
        cfg.mode = Mode::App;
        cfg.server.bind = "0.0.0.0:8099".into();
        cfg.snapshot_path = "/data/snapshot.json".into();
        cfg.static_dir = "static".into();
        cfg.home_assistant.url = "http://supervisor/core".into();
        Ok(cfg)
    }

    pub fn load() -> Result<Config, ConfigError> {
        let path = std::env::var("MIRROR_CONFIG").unwrap_or_else(|_| "config.toml".to_string());
        let mut cfg = match std::env::var("MIRROR_MODE").as_deref() {
            Ok("app") => Self::app_options(
                &std::fs::read_to_string("/data/options.json")
                    .map_err(|_| ConfigError::new("App mode requires /data/options.json"))?,
            )?,
            Ok("standalone") | Err(_) => Self::read_config_file(&path)?,
            _ => return Err(ConfigError::new("MIRROR_MODE must be app or standalone")),
        };
        if cfg.mode == Mode::App {
            cfg.home_assistant.token = std::env::var("SUPERVISOR_TOKEN").ok();
        } else {
            if let Ok(v) = std::env::var("MIRROR_BIND") {
                cfg.server.bind = v
            }
            if let Ok(v) = std::env::var("MIRROR_STATIC_DIR") {
                cfg.static_dir = v
            }
            if let Ok(v) = std::env::var("MIRROR_SNAPSHOT_PATH") {
                cfg.snapshot_path = v
            }
            if let Ok(v) = std::env::var("MIRROR_HA_URL") {
                cfg.home_assistant.url = v;
                cfg.home_assistant.enabled = true
            }
            cfg.home_assistant.token = std::env::var("MIRROR_HA_TOKEN").ok();
        }
        env_number("MIRROR_WEATHER_LAT", &mut cfg.weather.lat)?;
        env_number("MIRROR_WEATHER_LON", &mut cfg.weather.lon)?;
        env_number(
            "MIRROR_WEATHER_REFRESH_SECS",
            &mut cfg.weather.weather_refresh_secs,
        )?;
        env_number("MIRROR_AQI_REFRESH_SECS", &mut cfg.weather.aqi_refresh_secs)?;
        env_number("MIRROR_NEWS_REFRESH_SECS", &mut cfg.news.news_refresh_secs)?;
        env_number(
            "MIRROR_CALENDAR_REFRESH_SECS",
            &mut cfg.calendar.refresh_secs,
        )?;
        env_number(
            "MIRROR_CALENDAR_LOOKAHEAD_DAYS",
            &mut cfg.calendar.lookahead_days,
        )?;
        env_number("MIRROR_TRANSIT_REFRESH_SECS", &mut cfg.transit.refresh_secs)?;
        cfg.calendar.app_password = std::env::var("MIRROR_CALDAV_APP_PASSWORD")
            .ok()
            .filter(|v| !v.is_empty());
        cfg.transit.api_key = std::env::var("MIRROR_BKK_API_KEY")
            .ok()
            .filter(|v| !v.is_empty());
        cfg.isolate_invalid_calendar();
        cfg.validate()?;
        if cfg.calendar.enabled && cfg.calendar.app_password.is_none() {
            return Err(ConfigError::new(
                "calendar requires MIRROR_CALDAV_APP_PASSWORD or the caldav_password App option",
            ));
        }
        if cfg.transit.enabled && cfg.transit.api_key.is_none() {
            return Err(ConfigError::new(
                "transit requires MIRROR_BKK_API_KEY or the bkk_key App option",
            ));
        }
        Ok(cfg)
    }

    /// Read and parse a config file at `path`.
    ///
    /// A *missing* file is not an error: the built-in defaults are returned. A
    /// *present but malformed* file (invalid TOML, or a value that does not
    /// match the schema) is an error with an actionable message. This is split
    /// out from [`Config::load`] so the malformed-file path can be tested
    /// directly against a temp file without touching process-global env vars.
    fn read_config_file(path: &str) -> Result<Config, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(parsed) => Ok(parsed),
                Err(err) => Err(ConfigError::new(format!(
                    "config file {path:?} is not valid TOML / does not match the schema near byte {}. \
                     Fix the file (see config/mirror.example.toml) or remove it to use defaults.",
                    err.span().map_or(0, |r| r.start)
                ))),
            },
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
                Err(ConfigError::new(format!("cannot read {path}: {err}")))
            }
            Err(_) => {
                // No config file present — that is fine, defaults apply.
                Ok(Config::default())
            }
        }
    }

    /// Validate the configuration, returning an actionable [`ConfigError`] for
    /// the first problem found.
    ///
    /// This is the "fail fast" gate (Slice 7): every value that would otherwise
    /// cause a confusing runtime failure (an unparseable bind address, an
    /// out-of-range coordinate, a zero refresh interval, an empty feed URL) is
    /// checked here, with a message that names the offending field and says what
    /// to change. A missing config file is *not* an error (defaults apply); this
    /// only rejects values that are present but wrong.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.display.pixel_art.validate()?;
        if self.display.timezone.parse::<chrono_tz::Tz>().is_err() {
            return Err(ConfigError::new(
                "display.timezone must be an IANA timezone such as Europe/Budapest",
            ));
        }
        let mut names = std::collections::HashSet::new();
        let mut starts = std::collections::HashSet::new();
        for p in &self.display.periods {
            if !matches!(p.name.as_str(), "morning" | "daytime" | "evening" | "night")
                || !names.insert(&p.name)
                || !starts.insert(&p.start)
                || p.start.len() != 5
                || chrono::NaiveTime::parse_from_str(&p.start, "%H:%M").is_err()
                || p.sections.iter().any(|s| {
                    !matches!(
                        s.as_str(),
                        "weather"
                            | "climate"
                            | "calendar"
                            | "transit"
                            | "news"
                            | "energy"
                            | "history"
                            | "forecast"
                            | "indoor"
                            | "air_quality"
                            | "electricity"
                            | "lighting"
                            | "pixel_art"
                            | "purifier"
                            | "ups"
                            | "diagnostics"
                    )
                })
            {
                return Err(ConfigError::new("display.periods requires unique period names and HH:MM starts and known sections (see example)"));
            }
        }
        if names.is_empty() {
            return Err(ConfigError::new(
                "display.periods must contain at least one period",
            ));
        }
        let ha = &self.home_assistant;
        if !(1..=60).contains(&self.timeout_secs)
            || !(10..=3600).contains(&self.snapshot_secs)
            || !(10..=3600).contains(&ha.refresh_secs)
            || !(60..=604800).contains(&ha.stale_secs)
            || !(0..=48).contains(&ha.history_hours)
        {
            return Err(ConfigError::new("expected timeout_secs 1..60, snapshot_secs and Home Assistant refresh_secs 10..3600, stale_secs 60..604800 and history_hours 0..48"));
        }
        if !(5..=300).contains(&ha.controls.auto_close_secs) {
            return Err(ConfigError::new(
                "home_assistant.controls.auto_close_secs must be 5..300",
            ));
        }
        ha.validate_devices()?;
        if ha.enabled {
            if !valid_http(&ha.url)
                || ha.url.contains('?')
                || ha.token.as_deref().is_none_or(|t| t.trim().is_empty())
            {
                return Err(ConfigError::new("Home Assistant needs a valid server URL and MIRROR_HA_TOKEN (SUPERVISOR_TOKEN in App mode)"));
            }
            if ha.targets().next().is_none() {
                return Err(ConfigError::new(
                    "configure at least one Home Assistant entity or disable the provider",
                ));
            }
            for (key, id) in ha.entities() {
                let prefix = if key == "weather" {
                    "weather."
                } else {
                    "sensor."
                };
                if !id.strip_prefix(prefix).is_some_and(|s| {
                    !s.is_empty()
                        && s.bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
                }) {
                    return Err(ConfigError::new(format!(
                        "home_assistant.{key} must be a single {prefix} entity or empty"
                    )));
                }
            }
        }
        if self.news.feeds.len() > 16
            || self.transit.stops.len() > 16
            || self.calendar.lookahead_days > 90
            || !(1..=100).contains(&self.article_limit)
        {
            return Err(ConfigError::new(
                "maximum 16 feeds or stops, 90 calendar days and article_limit 1..100",
            ));
        }
        if !valid_http(&self.weather.forecast_base_url)
            || !valid_http(&self.weather.air_quality_base_url)
            || !valid_http(&self.transit.base_url)
        {
            return Err(ConfigError::new(
                "weather and transit base URLs must be http(s) without credentials",
            ));
        }
        // Bind address must parse as a socket address (host:port).
        if let Err(err) = self.server.bind.parse::<std::net::SocketAddr>() {
            return Err(ConfigError::new(format!(
                "server.bind {:?} is not a valid host:port address ({err}); \
                 use e.g. 127.0.0.1:3000",
                self.server.bind
            )));
        }

        // Display: timezone and locale must be non-empty.
        if self.display.timezone.trim().is_empty() {
            return Err(ConfigError::new(
                "display.timezone must be a non-empty IANA timezone (e.g. Europe/Budapest)",
            ));
        }
        if self.display.locale.trim().is_empty() {
            return Err(ConfigError::new(
                "display.locale must be a non-empty BCP-47 locale (e.g. hu-HU)",
            ));
        }

        // Weather: coordinates must be finite and in range.
        if !self.weather.lat.is_finite() || self.weather.lat < -90.0 || self.weather.lat > 90.0 {
            return Err(ConfigError::new(format!(
                "weather.lat {} is out of range [-90, 90] (WGS-84 decimal degrees)",
                self.weather.lat
            )));
        }
        if !self.weather.lon.is_finite() || self.weather.lon < -180.0 || self.weather.lon > 180.0 {
            return Err(ConfigError::new(format!(
                "weather.lon {} is out of range [-180, 180] (WGS-84 decimal degrees)",
                self.weather.lon
            )));
        }

        // Refresh intervals must be positive (a zero interval would busy-loop).
        if self.weather.weather_refresh_secs == 0 {
            return Err(ConfigError::new(
                "weather.weather_refresh_secs must be > 0 (seconds)",
            ));
        }
        if self.weather.aqi_refresh_secs == 0 {
            return Err(ConfigError::new(
                "weather.aqi_refresh_secs must be > 0 (seconds)",
            ));
        }
        if self.news.news_refresh_secs == 0 {
            return Err(ConfigError::new(
                "news.news_refresh_secs must be > 0 (seconds)",
            ));
        }
        if self.calendar.refresh_secs == 0 {
            return Err(ConfigError::new(
                "calendar.refresh_secs must be > 0 (seconds)",
            ));
        }
        if self.calendar.lookahead_days == 0 {
            return Err(ConfigError::new(
                "calendar.lookahead_days must be > 0 (days)",
            ));
        }

        // Transit: the refresh interval must be positive (a zero interval would
        // busy-loop), and an enabled transit section needs at least one stop.
        if self.transit.refresh_secs == 0 {
            return Err(ConfigError::new(
                "transit.refresh_secs must be > 0 (seconds)",
            ));
        }
        if !(1..=180).contains(&self.transit.walking_minutes) {
            return Err(ConfigError::new(
                "transit.walking_minutes must be in 1..180",
            ));
        }
        if self.transit.enabled
            && (self.transit.stops.is_empty()
                || self.transit.stops.iter().any(|s| s.trim().is_empty()))
        {
            return Err(ConfigError::new(
                "transit.stops must list at least one BKK FUTÁR stop when transit.enabled = true",
            ));
        }

        // Paths must be non-empty.
        if self.static_dir.trim().is_empty() {
            return Err(ConfigError::new(
                "static_dir must be a non-empty path to the static frontend",
            ));
        }
        if self.snapshot_path.trim().is_empty() {
            return Err(ConfigError::new(
                "snapshot_path must be a non-empty path for the last-good snapshot",
            ));
        }

        // News feeds: if any are configured, each must carry a valid http(s) URL.
        for (i, feed) in self.news.feeds.iter().enumerate() {
            if feed.url.trim().is_empty() {
                return Err(ConfigError::new(format!(
                    "news.feeds[{i}].url must be a non-empty http(s) feed URL",
                )));
            }
            if !valid_http(&feed.url) {
                return Err(ConfigError::new(format!(
                    "news.feeds[{i}].url must start with http:// or https:// and omit credentials"
                )));
            }
        }

        // Calendar: when enabled, the server URL and username are required.
        if self.calendar.enabled {
            if self.calendar.url.trim().is_empty() {
                return Err(ConfigError::new(
                    "calendar.url must be a non-empty CalDAV server URL when calendar.enabled = true",
                ));
            }
            if !valid_http(&self.calendar.url) {
                return Err(ConfigError::new(
                    "calendar.url must start with http:// or https:// and omit credentials",
                ));
            }
            if self.calendar.username.trim().is_empty() {
                return Err(ConfigError::new(
                    "calendar.username must be a non-empty CalDAV account when calendar.enabled = true",
                ));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    //! Slice 7: configuration fails fast with an actionable error.
    //!
    //! These tests exercise the validation gate directly (no network, no env
    //! vars, no port) so they are deterministic and safe to run in parallel.

    use super::*;

    /// A unique temp file path per test (no cross-test interference).
    fn temp_path(name: &str) -> std::path::PathBuf {
        let n = std::process::id();
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!("mm-config-{n}-{t}-{name}"))
    }

    /// The built-in defaults must always be valid (the mirror is usable out of
    /// the box with no config file).
    #[test]
    fn default_config_is_valid() {
        let cfg = Config::default();
        cfg.validate().expect("defaults must validate");
    }

    /// A present but malformed config file fails fast with an actionable error
    /// (acceptance criterion: "invalid … configuration fails fast").
    #[test]
    fn malformed_toml_fails_fast() {
        let path = temp_path("malformed.toml");
        std::fs::write(&path, "this is [ not valid toml ===").expect("write bad config");
        let err = Config::read_config_file(path.to_str().unwrap())
            .expect_err("malformed config must be rejected");
        // The message must be actionable: name the file and point to a fix.
        let msg = err.to_string();
        assert!(
            msg.contains("not valid TOML"),
            "message should explain the problem: {msg}"
        );
        assert!(
            msg.contains("mirror.example.toml"),
            "message should point to a fix: {msg}"
        );
        let _ = std::fs::remove_file(&path);
    }

    /// A missing config file is not an error: defaults apply (the mirror is
    /// fully usable out of the box).
    #[test]
    fn missing_file_uses_defaults() {
        let path = temp_path("does-not-exist.toml");
        let cfg = Config::read_config_file(path.to_str().unwrap())
            .expect("a missing config file must not be an error");
        assert_eq!(cfg.server.bind, "127.0.0.1:3000");
        cfg.validate().expect("defaults must validate");
    }

    #[test]
    fn calendar_lookahead_is_configurable_and_must_be_positive() {
        for days in [1, 2, 7] {
            let cfg: Config = toml::from_str(&format!("[calendar]\nlookahead_days = {days}\n"))
                .expect("valid days");
            assert_eq!(cfg.calendar.lookahead_days, days);
            cfg.validate().expect("positive days validate");
        }
        let mut cfg = Config::default();
        cfg.calendar.lookahead_days = 0;
        assert!(cfg
            .validate()
            .unwrap_err()
            .to_string()
            .contains("calendar.lookahead_days"));
    }

    /// A valid config file parses and validates.
    #[test]
    fn valid_file_parses_and_validates() {
        let path = temp_path("valid.toml");
        std::fs::write(
            &path,
            "static_dir = \"static\"\n[weather]\nlat = 47.5\nlon = 19.0\n",
        )
        .expect("write config");
        let cfg = Config::read_config_file(path.to_str().unwrap()).expect("parse");
        assert!((cfg.weather.lat - 47.5).abs() < f64::EPSILON);
        cfg.validate().expect("valid config must validate");
        let _ = std::fs::remove_file(&path);
    }

    /// An unparseable bind address fails fast, naming the field.
    #[test]
    fn invalid_bind_fails() {
        let mut cfg = Config::default();
        cfg.server.bind = "not-an-address".to_string();
        let err = cfg.validate().expect_err("invalid bind must be rejected");
        assert!(
            err.to_string().contains("server.bind"),
            "message should name the field: {}",
            err
        );
    }

    /// Out-of-range coordinates fail fast, naming the field.
    #[test]
    fn out_of_range_coordinates_fail() {
        let mut cfg = Config::default();
        cfg.weather.lat = 91.0;
        let err = cfg.validate().expect_err("lat > 90 must be rejected");
        assert!(
            err.to_string().contains("weather.lat"),
            "message should name the field: {err}"
        );

        let mut cfg = Config::default();
        cfg.weather.lon = -181.0;
        let err = cfg.validate().expect_err("lon < -180 must be rejected");
        assert!(
            err.to_string().contains("weather.lon"),
            "message should name the field: {err}"
        );
    }

    /// A zero refresh interval would busy-loop, so it fails fast.
    #[test]
    fn zero_refresh_interval_fails() {
        let mut cfg = Config::default();
        cfg.weather.weather_refresh_secs = 0;
        let err = cfg.validate().expect_err("zero refresh must be rejected");
        assert!(
            err.to_string().contains("weather_refresh_secs"),
            "message should name the field: {err}"
        );
    }

    /// A configured feed with an empty or non-http URL fails fast.
    #[test]
    fn bad_feed_url_fails() {
        let mut cfg = Config::default();
        cfg.news.feeds.push(FeedConfig {
            url: String::new(),
            name: String::new(),
        });
        let err = cfg.validate().expect_err("empty feed url must be rejected");
        assert!(
            err.to_string().contains("news.feeds[0].url"),
            "message should name the field: {err}"
        );

        let mut cfg = Config::default();
        cfg.news.feeds.push(FeedConfig {
            url: "ftp://example.com/feed".to_string(),
            name: String::new(),
        });
        let err = cfg
            .validate()
            .expect_err("non-http feed url must be rejected");
        assert!(
            err.to_string().contains("http:// or https://"),
            "message should explain the requirement: {err}"
        );
    }

    /// An enabled calendar with no username fails fast (it could never
    /// authenticate), naming the field.
    #[test]
    fn calendar_enabled_without_username_fails() {
        let mut cfg = Config::default();
        cfg.calendar.enabled = true;
        cfg.calendar.username = String::new();
        let err = cfg
            .validate()
            .expect_err("enabled calendar without username must be rejected");
        assert!(
            err.to_string().contains("calendar.username"),
            "message should name the field: {err}"
        );
    }

    /// A disabled calendar (the default) is valid even with an empty username.
    #[test]
    fn calendar_disabled_is_valid() {
        let cfg = Config::default();
        assert!(!cfg.calendar.enabled);
        cfg.validate().expect("disabled calendar must validate");
    }

    /// The BKK API key is read only from the `MIRROR_BKK_API_KEY` environment
    /// variable (acceptance criterion). A config file cannot supply it
    /// (`#[serde(skip)]`).
    #[test]
    fn transit_api_key_is_env_only() {
        let toml = r#"
[transit]
enabled = true
stops = ["BKK:9210001:1"]
api_key = "from-file-must-be-ignored"
refresh_secs = 30
"#;
        let cfg: Config = toml::from_str(toml).expect("parses");
        assert!(
            cfg.transit.api_key.is_none(),
            "config file must not supply the BKK API key: {:?}",
            cfg.transit.api_key
        );
        assert_eq!(cfg.transit.refresh_secs, 30);
        assert_eq!(cfg.transit.stops, vec!["BKK:9210001:1"]);
    }

    /// The transit refresh interval is independently configurable (separate
    /// from the weather / news / calendar intervals).
    #[test]
    fn transit_refresh_interval_independently_configurable() {
        let toml = r#"
[transit]
refresh_secs = 30
[weather]
weather_refresh_secs = 900
[news]
news_refresh_secs = 900
[calendar]
refresh_secs = 300
"#;
        let cfg: Config = toml::from_str(toml).expect("parses");
        assert_eq!(cfg.transit.refresh_secs, 30);
        assert_eq!(cfg.weather.weather_refresh_secs, 900);
        assert_eq!(cfg.news.news_refresh_secs, 900);
        assert_eq!(cfg.calendar.refresh_secs, 300);
    }

    /// An enabled transit section with no stops fails fast (it could never
    /// fetch), naming the field.
    #[test]
    fn transit_enabled_without_stops_fails() {
        let mut cfg = Config::default();
        cfg.transit.enabled = true;
        cfg.transit.stops = Vec::new();
        let err = cfg
            .validate()
            .expect_err("enabled transit without stops must be rejected");
        assert!(
            err.to_string().contains("transit.stops"),
            "message should name the field: {err}"
        );
    }

    /// A disabled transit section (the default) is valid even with no stops.
    #[test]
    fn transit_disabled_is_valid() {
        let cfg = Config::default();
        assert!(!cfg.transit.enabled);
        cfg.validate().expect("disabled transit must validate");
    }

    /// `ConfigError` implements `Display` and `Error` (so it can be printed and
    /// used as a boxed error).
    #[test]
    fn config_error_is_display_and_error() {
        let e = ConfigError::new("boom");
        assert_eq!(e.to_string(), "boom");
        let boxed: Box<dyn std::error::Error> = Box::new(e);
        assert_eq!(boxed.to_string(), "boom");
    }
}

#[cfg(test)]
mod app_tests {
    use super::*;
    #[test]
    fn app_calendar_requires_explicit_https_and_credentials() {
        for url in [
            "https://dav.example.test:8443/base",
            "https://caldav.icloud.com/",
        ] {
            let mut cfg = Config::app_options(
                &serde_json::json!({"calendar": {
                    "enabled":true, "url":url, "username":"user", "show_details":true,
                    "calendar_names":["Work"]
                }})
                .to_string(),
            )
            .unwrap();
            assert!(cfg
                .check_app_calendar()
                .unwrap_err()
                .contains("caldav_password"));
            cfg.calendar.app_password = Some("fixture".into());
            cfg.isolate_invalid_calendar();
            assert!(cfg.calendar.enabled && cfg.calendar.show_details);
            assert_eq!(cfg.calendar.url, url);
            assert_eq!(cfg.calendar.calendar_names, ["Work"]);
        }
    }

    #[test]
    fn invalid_app_calendar_cannot_start_worker_or_break_other_providers() {
        for calendar in [
            serde_json::json!({"enabled":true,"username":"user"}),
            serde_json::json!({"enabled":true,"url":"https://dav.example.test"}),
            serde_json::json!({"enabled":true,"url":42}),
            serde_json::json!({"enabled":true,"url":"https://dav.example.test","username":"user","refresh_secs":0}),
        ] {
            let mut cfg = Config::app_options(
                &serde_json::json!({"calendar":calendar,"article_limit":8}).to_string(),
            )
            .unwrap();
            cfg.calendar.app_password = Some("fixture".into());
            cfg.isolate_invalid_calendar();
            assert!(!cfg.calendar.enabled);
            assert!(cfg.calendar.url.is_empty());
            assert_eq!(cfg.article_limit, 8);
            cfg.validate().unwrap();
        }
        let mut cfg = Config::app_options(r#"{"calendar":{"enabled":false}}"#).unwrap();
        assert!(cfg.calendar.url.is_empty());
        cfg.check_app_calendar().unwrap();
        cfg.calendar.enabled = true;
        cfg.calendar.username = "user".into();
        cfg.calendar.app_password = Some("fixture".into());
        for url in [
            "",
            "invalid",
            "http://dav.test",
            "https:///dav.test",
            "https://user@dav.test",
            "https://dav.test/?x",
            "https://dav.test/#fragment",
        ] {
            cfg.calendar.url = url.into();
            assert!(cfg
                .check_app_calendar()
                .unwrap_err()
                .contains("calendar.url"));
        }
    }

    #[test]
    fn standalone_calendar_keeps_toml_and_legacy_default() {
        let cfg: Config = toml::from_str(
            "[calendar]\nenabled=true\nusername='local'\nurl='http://dav.test:8080'",
        )
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.calendar.url, "http://dav.test:8080");
        let cfg: Config = toml::from_str("[calendar]\nusername='user'").unwrap();
        assert_eq!(cfg.calendar.url, "https://caldav.icloud.com/");
    }

    #[test]
    fn legacy_app_options_keep_chart_and_meter_opt_in() {
        let mut cfg=Config::app_options(r#"{"home_assistant":{"enabled":true,"co2":"sensor.fixture","history_hours":12,"power":"sensor.fixture_power","energy_enabled":false}}"#).unwrap();
        cfg.home_assistant.token = Some("fixture".into());
        cfg.validate().unwrap();
        let ha = &cfg.home_assistant;
        assert_eq!(ha.history_hours, 12);
        assert!(ha.devices.is_empty() && ha.enabled_groups.is_empty());
        assert_eq!(
            ha.entities().collect::<Vec<_>>(),
            [("co2", "sensor.fixture")]
        );
    }

    #[test]
    fn app_locks_origin_paths_and_keeps_secrets_out_of_configuration() {
        let mut c = Config::app_options(
            r#"{"server":{"bind":"127.0.0.1:1"},"snapshot_path":"ignored",
            "home_assistant":{"enabled":true,"url":"https://example.com","token":"ignored",
            "second_room_temperature":"sensor.example_second_room_temperature","co2":"sensor.example_second_room_temperature"},"transit":{"api_key":"ignored"}}"#,
        )
        .unwrap();
        assert_eq!(c.mode, Mode::App);
        assert_eq!(c.server.bind, "0.0.0.0:8099");
        assert_eq!(c.snapshot_path, "/data/snapshot.json");
        assert_eq!(c.home_assistant.url, "http://supervisor/core");
        assert_eq!(
            c.home_assistant.co2,
            c.home_assistant.second_room_temperature
        );
        assert!(c.home_assistant.token.is_none() && c.transit.api_key.is_none());
        assert!(c.validate().is_err());
        c.home_assistant.token = Some("test".into());
        c.validate().unwrap();
        assert_eq!(c.home_assistant.entities().count(), 2);
        c.home_assistant.power = "sensor.example_power".into();
        c.home_assistant.energy = "sensor.example_energy".into();
        c.home_assistant.weather = "weather.home".into();
        c.home_assistant.energy_enabled = true;
        c.home_assistant.weather_enabled = true;
        assert_eq!(c.home_assistant.entities().count(), 5);
        for id in [
            "../states",
            "device_tracker.",
            "sensor.",
            "sensor.a,b",
            "sensor.a?x",
        ] {
            c.home_assistant.co2 = id.into();
            assert!(c.validate().is_err());
        }
    }

    #[test]
    fn seasonal_options_are_opt_in_and_ordered() {
        let legacy = Config::app_options("{}").unwrap();
        assert!(!legacy.display.pixel_art.enabled);
        let mut cfg = Config::app_options(
            r#"{"display":{"pixel_art":{"enabled":true,"scenes":["woods_cabin","fireplace"]}}}"#,
        )
        .unwrap();
        cfg.display.periods[0].sections.push("pixel_art".into());
        cfg.validate().unwrap();
        let art = &mut cfg.display.pixel_art;
        assert!(art.enabled);
        assert_eq!(art.scenes, ["woods_cabin", "fireplace"]);
        assert_eq!(art.fps, 8);
        art.scenes.pop();
        art.start = "02-29".into();
        art.validate().unwrap();
        for fps in [0, 1, 12, 13] {
            art.fps = fps;
            assert_eq!(art.validate().is_ok(), matches!(fps, 1 | 12));
        }
        art.fps = 8;
        for bad in ["12-32", "02-30", "13-01", "1-01", "01-1", "00-00"] {
            art.end = bad.into();
            assert!(art.validate().is_err());
        }
        art.end = "03-01".into();
        for names in [
            "",
            "unknown",
            "fireplace fireplace",
            "woods_cabin fireplace woods_cabin",
        ] {
            art.scenes = names.split_whitespace().map(str::to_owned).collect();
            assert!(art.validate().is_err());
        }
    }

    #[test]
    fn standalone_example_and_bad_schedules() {
        let mut c: Config = toml::from_str(include_str!("../config/mirror.example.toml")).unwrap();
        c.validate().unwrap();
        assert_eq!(c.mode, Mode::Standalone);
        assert!(!c.home_assistant.enabled);
        c.display.periods[0].start = "09:00".into();
        assert!(c.validate().is_err());
        c.display.periods[0].start = "29:00".into();
        assert!(c.validate().is_err());
        c.display.periods = periods();
        c.display.timezone = "not a timezone".into();
        assert!(c.validate().is_err());
    }
}
