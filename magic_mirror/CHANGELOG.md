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
