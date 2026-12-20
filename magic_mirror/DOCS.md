# Magic Mirror setup

Use **Settings → Apps → Install app → menu → Repositories**. Add the following repository once.

```text
https://github.com/david-hajnal/mushroom
```

Check for updates and select **Magic Mirror → Install** from the repository. The untagged image field uses the manifest version in GHCR. Leave protection mode on. If the image cannot be pulled, verify the release is public and the host can reach GHCR. Do not select a local source build on a low-memory host.

## First run

1. Open **Configuration**. Keep the existing option structure. In YAML mode edit the options directly without an outer options key. The initial display uses Open-Meteo and Budapest city coordinates. Change the coordinates or disable `open_meteo` to avoid transmitting them.
2. In **Developer Tools → States**, verify each desired sensor individually. Under `home_assistant`, enter verified IDs for `living_temperature`, `living_humidity`, `co2`, `air_quality`, `second_room_temperature` and `second_room_humidity`. Use sensor IDs and clear unused mappings. Set `enabled` to true only after configuration. The second room is labelled Second room. No user access token is required.
3. Save and enable **Start on boot** and **Watchdog**. Start the App, check **Log**, then select **Open Web UI**. Optionally select **Show in sidebar**. Use an administrator account for initial testing. Restart the App after configuration changes.
4. Compare the dashboard with the selected states. CO₂ uses ppm, humidity uses percent, temperatures display in Celsius. State polls default to 60 seconds. A missing reading can mark the section unavailable while others continue. Adjust `stale_secs` for slowly reporting sensors.

Supervisor grants administrator-level Core proxy access. The code only reads configured states and filtered CO₂ history. Keep Ingress authentication enabled and never share session URLs. No MQTT, device, host-network or Docker access is requested.

While providers start, the display shows “Waiting for data”. Failed requests show “Unavailable” or leave cached data visible as stale. An empty calendar or departure list has its own message. A disconnected browser retries automatically.

## Optional device groups

Both `enabled_groups` and `devices` start empty. Use a list of group names and a list of entries with `group`, `label` and `entity_id` under `home_assistant`. For sensors, optionally set `measurement` to an expected device class such as `pm25`. Existing 0.1.3 mappings work unchanged. Leave experimental electricity disabled until the meter is verified. Add the same group names to the desired display periods. Available groups are `indoor`, `air_quality`, `electricity`, `lighting`, `purifier`, `ups` and `diagnostics`. See HA_DEVICES.md in the matching repository revision for private discovery and mapping instructions.

## Optional data

- History needs Recorder coverage. Five-minute averages weight recorded states by their duration. Unknown or unavailable intervals contribute no time. A stable state can span multiple bars. The chart needs two bars. During scheduled periods a message explains missing data, and stale bars remain visible within the window. Set `history_hours` from 0 to 48, default 24. Zero disables requests. Reduce the window if the response exceeds 2 MiB.
- Enable `weather_enabled` with a weather entity for current conditions in the same slot. Open-Meteo supplies forecast, pressure and European AQI. For experimental electricity configure `power` and `energy` first, then enable `energy_enabled`.
- BKK needs `transit.stops`, optional quoted `routes`, `transit.enabled` and top-level `bkk_key`. The upcoming horizon is `walking_minutes`. Use public RSS/Atom URLs and optional names in `news.feeds`. The default article limit is 12.
- Enter credentials privately in Supervisor. Protect resolved options, private data and backups. Never share raw logs, snapshots or configuration.
- Set `display.timezone` and unique local HH:MM starts in `display.periods`. Defaults are morning 07:00, daytime 09:00, evening 18:00 and night 20:00. History appears morning and evening by default. Night dims the page. Section visibility does not restrict backend data access.

## CO₂ chart troubleshooting

Check the configured local period first. By default the chart appears from 07:00 to 09:00 and 18:00 to 20:00. The current reading has a separate request and remains visible during climate periods even when history is disabled.

In 0.1.2 the chart disappeared below two bars. The adapter skipped Recorder’s initial state and counted only changes, so a steady sensor could leave too few bars. A partial response could also erase an overlapping cached bar. An empty response advanced freshness even though no history arrived. Local tests reproduce these conditions. They do not establish which occurred on a particular installation.

Check the App log for `provider=history` outcomes and counts. An empty response keeps prior bars stale until they leave the window. An explicit unknown state stops accumulation. Recorder cannot distinguish a silent reporting gap from a stable value unless it records a transition. A response over 2 MiB fails without clearing the cache.

## CalDAV calendars

When upgrading from 0.1.1, enter the server explicitly, even for iCloud. Leave the calendar disabled until you have verified the HTTPS host. The App sends HTTP Basic credentials on its first discovery request. Use the server account name and enter its password privately in the top-level `caldav_password` field. The entrypoint passes it to Rust as `MIRROR_CALDAV_APP_PASSWORD`. Never put credentials in the URL.

Merge these example settings into your existing options. Replace the example URL and username before enabling.

```yaml
calendar:
  enabled: true
  url: "https://dav.example.org"
  username: "calendar-user"
  calendar_names: []
  show_details: false
  refresh_secs: 300
  lookahead_days: 7
```

The client appends `/.well-known/caldav` to the base URL. Omit query strings and fragments. Custom discovery redirects and DAV links must stay on the same HTTPS host and port. Use the canonical server if discovery points elsewhere. For iCloud, explicitly use `https://caldav.icloud.com/` with the account and app-specific password. Discovery can follow numbered iCloud CalDAV shards.

An empty list selects all discovered calendars. To filter, list exact display names. Busy-only mode hides names, titles and locations. Set `show_details` to true to display them. Descriptions remain hidden. Events may disappear after their start.

A disabled calendar needs no URL. Missing or invalid calendar settings leave calendar data unavailable while other providers run. Check the App log for `provider=calendar`, correct the named option, save and restart. Standalone TOML retains its existing default endpoint.

## Updates and recovery

Back up the App including its private data before updates. In the App store check for updates, review the changelog and select **Update**. Check Ingress and logs again. Cached data from /data/snapshot.json starts stale until refreshed. The default save interval is 120 seconds. Check Supervisor logs for image errors and App logs for provider failures. A provider outage should leave the watchdog healthy.

If an update fails, restore only Magic Mirror from the matching backup. Preserve old version tags in GHCR for recovery. Uninstall only this App to remove it. Existing local installations have a different ID and separate data. Record settings privately and migrate manually before removing the old App.

## Optional lighting controls in 0.1.5

The display stays passive by default. To enable controls, merge the following example into the App options. Preserve your existing devices, groups and other settings. Replace the fictional ID with a verified individual light. Include `lighting` in the desired `display.periods[].sections`, save and restart. The schedule controls visibility only.

```yaml
home_assistant:
  enabled: true
  enabled_groups: [lighting]
  devices:
    - group: lighting
      label: Desk
      entity_id: light.example_desk
  controls:
    enabled: true
    lighting: true
    auto_close_secs: 15
```

Both switches default to false. The timeout defaults to 15 seconds and accepts 5–300. The App reads these settings from Supervisor options. No new environment variable or access token is required. Only explicitly mapped lights participate. Leave aggregate groups out of the mappings.

**Access** Anyone who can use an authenticated Ingress session for this App can operate the enabled lights using the App's Core permissions. Check who can access the dashboard and the physical kiosk before enabling controls. Individual Core user entity permissions are not reapplied. Keep the port private and use a trusted HTTPS origin. Standalone always remains read-only, even with both switches enabled.

The App checks the actual Supervisor socket peer and requires a Supervisor-provided user ID. Older Ingress versions without identity forwarding remain passive. Commands also require a matching browser origin and forwarded scheme and host, a custom request header and JSON. Missing or inconsistent proxy headers can prevent commands. Never work around this by publishing the port or fabricating identity headers.

**Operation** Select one fresh light by touch, mouse or keyboard. Use the switch to turn it on or off. Dimmable lights offer 1–100%. White temperature requires the color_temp mode and valid minimum and maximum Kelvin attributes. RGB is unavailable. Sliders stay disabled while off. Adjustments preview locally and commit on release or keyboard change. Use Close or Escape to dismiss the panel.

The server checks power again before adjustments, then sends one light action and reads back that light up to three times. A matching Home Assistant state confirms the display value. Some integrations report an optimistic state before hardware responds. If confirmation fails, check the device before retrying. Normal polling continues.

**Freshness** A successful valid read renews the light's fetch timestamp even if its source timestamps have stayed fixed for hours. Failed, unknown and unavailable reads retain stale last-good values or show unavailable without a previous value. Restored snapshots stay stale until a successful read. Environmental sensors still age by source timestamp.

### Manual verification and rollback

1. Back up the 0.1.4 App and settings. In a test installation, verify passive rows with the default switches and a light unchanged beyond the stale threshold.
2. Enable one test light. Confirm opening, switching rows, Escape, timeout, keyboard focus and the absence of writes on open or refresh.
3. With a simulator, verify explicit power, both slider limits, a drag across a dashboard refresh, and readback before the next poll. Check unsupported controls and off-state lockout.
4. Simulate delayed updates, a rejected service and an unavailable entity. Check feedback, independent rows, stale restart and recovery. Confirm direct, cross-origin and standalone writes fail.
5. For immediate rollback, disable either control switch and restart. To revert the version, restore the 0.1.4 App backup including its settings and data. Verify passive rows after recovery.

## Seasonal pixel art

The Christmas cards start disabled. Merge these keys into your existing `display` options. Keep your own timezone, start times and functional sections as needed. The example shows a recommended schedule.

```yaml
display:
  timezone: Europe/Budapest
  pixel_art:
    enabled: true
    theme: christmas
    scenes: [fireplace, woods_cabin]
    fps: 8
    seasonal: true
    start: "12-01"
    end: "01-06"
  periods:
    - name: morning
      start: "07:00"
      sections: [weather, climate, history, calendar, pixel_art, transit, lighting]
    - name: daytime
      start: "09:00"
      sections: [weather, climate, calendar, pixel_art, transit, news, lighting]
    - name: evening
      start: "18:00"
      sections: [weather, climate, history, calendar, forecast, pixel_art, lighting]
    - name: night
      start: "20:00"
      sections: [weather, climate]
```

Choose one or both distinct scenes in left-to-right order. Set `fps` from 1 to 12. Dates use quoted MM-DD values in the display timezone. Both endpoints count, including ranges across New Year. The example runs from December 1 through January 6. Set `seasonal: false` for year-round use. Only periods listing `pixel_art` can show the cards. The dashboard rechecks on its existing refresh cycle, normally within 15 seconds of midnight or a period change.

The cards use spare agenda space and disappear when content needs the room. Amber squares are decorative. Reduced motion keeps a still frame. All graphics are drawn locally and require no additional provider or device access.
