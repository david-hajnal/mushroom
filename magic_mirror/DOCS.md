# Magic Mirror setup

Use **Settings → Apps → Install app → menu → Repositories**. Add the following repository once.

```text
https://github.com/david-hajnal/mushroom
```

Check for updates and select **Magic Mirror → Install** from the repository. The untagged image field uses the manifest version in GHCR. Leave protection mode on. If the image cannot be pulled, verify the release is public and the host can reach GHCR. Do not select a local source build on a low-memory host.

## First run

1. Open **Configuration**. Keep the existing option structure. In YAML mode edit the options directly without an outer options key. The initial display uses Open-Meteo and Budapest city coordinates. Change the coordinates or disable `open_meteo` to avoid transmitting them.
2. In **Developer Tools → States**, verify each desired sensor individually. Under `home_assistant`, replace the example values for `living_temperature`, `living_humidity`, `co2`, `air_quality`, `second_room_temperature` and `second_room_humidity`. Use sensor IDs and clear unused mappings. Set `enabled` to true only after configuration. The second room is labelled Second room. No user access token is required.
3. Save and enable **Start on boot** and **Watchdog**. Start the App, check **Log**, then select **Open Web UI**. Optionally select **Show in sidebar**. Use an administrator account for initial testing. Restart the App after configuration changes.
4. Compare the dashboard with the selected states. CO₂ uses ppm, humidity uses percent, temperatures display in Celsius. State polls default to 60 seconds. A missing reading can mark the section unavailable while others continue. Adjust `stale_secs` for slowly reporting sensors.

Supervisor grants administrator-level Core proxy access. The code only reads configured states and filtered CO₂ history. Keep Ingress authentication enabled and never share session URLs. No MQTT, device, host-network or Docker access is requested.

## Optional data

- History needs Recorder coverage. Five-minute averages use recorded samples, with gaps left empty. Set `history_hours` from 0 to 48, default 24. Zero disables requests. Reduce the window if the response exceeds 2 MiB.
- Enable `weather_enabled` with a weather entity for current conditions in the same slot. Open-Meteo supplies forecast, pressure and European AQI. For experimental electricity configure `power` and `energy` first, then enable `energy_enabled`.
- Apple CalDAV uses `calendar.username`, `calendar.calendar_names`, `calendar.enabled` and the top-level `caldav_password` field for an app-specific password. Empty names select every calendar. Keep `show_details` false for Busy-only events. Enabling details exposes names, titles and locations. Descriptions remain hidden. Events may disappear after their start.
- BKK needs `transit.stops`, optional quoted `routes`, `transit.enabled` and top-level `bkk_key`. The upcoming horizon is `walking_minutes`. Use public RSS/Atom URLs and optional names in `news.feeds`. The default article limit is 12.
- Enter credentials privately in Supervisor. Protect resolved options, private data and backups. Never share raw logs, snapshots or configuration.
- Set `display.timezone` and unique local HH:MM starts in `display.periods`. Defaults are morning 07:00, daytime 09:00, evening 18:00 and night 20:00. History appears morning and evening by default. Night dims the page. Section visibility does not restrict backend data access.

## Updates and recovery

Back up the App including its private data before updates. In the App store check for updates, review the changelog and select **Update**. Check Ingress and logs again. Cached data from /data/snapshot.json starts stale until refreshed. The default save interval is 120 seconds. Check Supervisor logs for image errors and App logs for provider failures. A provider outage should leave the watchdog healthy.

If an update fails, restore only Magic Mirror from the matching backup. Preserve old version tags in GHCR for recovery. Uninstall only this App to remove it. Existing local installations have a different ID and separate data. Record settings privately and migrate manually before removing the old App.
