# 0.1.6

- Add optional seasonal Christmas fireplace and snowy cabin cards. Existing displays remain unchanged until enabled and scheduled.

# 0.1.5

- Keep unchanged lights fresh after valid reads. Preserve stale fallback across failures and restarts.
- Add optional Ingress controls for power, brightness and white temperature with targeted readback. Both switches default to off. Standalone stays read-only.

# 0.1.4

- Add optional scheduled rows for rooms, air quality, experimental electricity, lights, purifiers, UPS and diagnostics. All new groups start disabled.
- Configure individual labels and optional sensor classes. New installations start with blank entity mappings. Existing explicit mappings and CO₂ history remain supported.
- Show loading, unavailable and cached readings independently, including after a browser disconnect.
- Add read-only discovery tools and setup instructions in HA_DEVICES.md.

# 0.1.3

- Show loading, empty and unavailable states independently for enabled providers. Keep cached values visible and mark them stale on disconnection.
- Keep scheduled CO₂ chart space and show the current reading separately. Explain missing or insufficient history.
- Use time-weighted Recorder states for five-minute bars. Retain cached buckets across partial and empty refreshes and report history outcomes without logging sensor data.

# 0.1.2

- Restore custom HTTPS CalDAV servers. Existing App users must set `calendar.url` explicitly, including for iCloud. Standalone defaults are unchanged.
- Keep the dashboard running when calendar settings are incomplete. Check the App log for the field to correct.
- Block cross-origin CalDAV credential forwarding except between supported iCloud CalDAV hosts.

# 0.1.1

- Initial Supervisor App package for aarch64 and amd64 with Ingress and private persistent storage.
- Add Home Assistant climate, filtered CO₂ history, optional weather and experimental electricity readings.
- Add time-based sections, English formatting and real provider health. Restore cached values as stale and refresh independently of visitors.
- Remove sample calendar and transit data. Calendar details now default to hidden. Calendar IDs are opaque and old unscoped calendar snapshots require a fresh sync.
- Request European AQI and a next-day temperature range from Open-Meteo.
