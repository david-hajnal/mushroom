# Optional Home Assistant devices

## Assessment

The 0.1.3 adapter supports two fixed room temperature/humidity pairs, CO₂ and its history, an air-quality reading, experimental power and energy, and local weather. The private mapping stays outside version control. Existing explicit mappings remain valid. Fresh configurations start with empty mappings. Clear any saved example values from older options before enabling the provider.

The extension uses the same REST client, sequential state poll, per-field retries, cache, atomic snapshot and dashboard endpoint. Each active mapping adds one GET per pass outside cooldown. Slow requests can lengthen the pass. There is no state-list request in the server. Only the original CO₂ slot requests history. The optional `home_assistant.devices` array carries group, owner label, status and a nullable reading. It is omitted when empty. Status remains the worst active reading. Pending readings show “Waiting for data”. Failed readings show “Unavailable”, and failed refreshes retain marked stale values. Snapshot reuse checks the group, list position, measurement and source ID. Reordering entries may require a fresh poll. Snapshots contain source IDs and must stay private.

Lighting freshness uses the last successful valid fetch. Source timestamps remain available in `updated_at`. Other readings still age by their source timestamps. See [App lighting setup and verification](magic_mirror/DOCS.md#optional-lighting-controls-in-015) for opt-in controls and access restrictions.

## Owner-run discovery

### Browser session (including SSH proxy HTTP 401 or 403)

On macOS, run `pbcopy < deploy/discover-ha.jinja` from the repository root. In an already authenticated Home Assistant session open **Developer Tools → Template**, replace the editor contents with the clipboard and inspect the rendered table. No Home Assistant configuration changes are required. The template runs against existing states without a separate API credential. Leave `show_ids` false for sharing. For private mapping only, change it to true in the editor. Review custom units and classes before sharing.

### SSH terminal with existing Core proxy access

From the repository root on a trusted computer, run the first command for an anonymous inventory. The second prints exact IDs for private use only.

```sh
ssh homeassistant 'sh -s' < deploy/discover-ha.sh
ssh homeassistant 'sh -s -- --local-ids' < deploy/discover-ha.sh
```

The script needs an SSH terminal that already has Core proxy permission, curl and jq. It reads the state list once inside the terminal, filtering before output. It sends the existing Supervisor credential through a pipe. It writes no files. The anonymous numbers reflect sorted order for that run only. The filter uses domain, class and name heuristics, so some candidates may be missed or irrelevant. Availability means the state is present and neither unknown nor unavailable. It does not establish accuracy or freshness.

If access is unavailable, use an existing authenticated session at <http://homeassistant.local> on the trusted LAN. In **Developer Tools → States**, inspect the domains below. Record only the selected ID, device class, unit and availability locally. For lights check whether brightness exists when on. No service call is needed. Never paste a token into a command or send it over plain HTTP. Do not change terminal permissions. Review all output before sharing. Omit identifying labels, IDs, custom units, location data and unrelated rows. Share only anonymized candidates.

## Supported mappings

| Group and period key | Select only when verified | Owner decision |
| --- | --- | --- |
| `indoor` | Temperature sensors in °C or °F and humidity in % | Choose additional rooms and short labels. °F converts to °C. |
| `air_quality` | CO₂ in ppm, particulate mass, VOC, AQI or recognized quality text | Identify each pollutant. Reserve the existing CO₂ slot for the chart. |
| `electricity` | Power in W, kW or MW, energy in Wh, kWh or MWh and voltage in V | Distinguish current power, import/export and meter reset period. No totals are inferred. |
| `lighting` | Light entities with on/off state | Choose individual lights. Leave aggregate groups unmapped. Brightness 0–255 becomes a rounded percentage when on. |
| `purifier` | Fan, switch, binary sensor or sensor | Verify on/off meaning, mode and any numeric filter-life sensor separately. |
| `ups` | Sensor or binary sensor | Verify summary status, battery charge, load and runtime units. |
| `diagnostics` | Sensor or binary sensor | Select only non-sensitive metrics. Confirm what On means for each binary sensor. |

1. Keep absent or uncertain groups disabled. Compare candidates with existing mappings and avoid duplicates. Confirm availability and units on the installation. Unrecognized text states need a reviewed mock and parser change before use. Numeric UPS, purifier and diagnostic measurements retain reported units.
2. Select a display label per entity, up to 32 characters. Labels, values and units are visible through the dashboard API even outside scheduled periods. Keep them non-sensitive. A maximum of 32 entries limits the poll workload. Start with a few and check portrait fit.
3. After owner approval, verify one group at a time against the selected Core states. Check period transitions, stale recovery, Ingress and standalone layout. Recheck existing chart and loading behavior. No device or Recorder changes are required.

## Configuration

Under the existing `home_assistant` block set `enabled` to true only when ready. Standalone uses the configured Core URL and environment-only `MIRROR_HA_TOKEN`. The App uses the Supervisor proxy. Both use the same two lists. Replace the angle-bracket placeholder privately before use.

```toml
# Inside [home_assistant]
enabled_groups = ["lighting"]
devices = [
  { group = "lighting", label = "Lamp", entity_id = "<verified light ID>" },
]
```

```yaml
# Inside the App's home_assistant options
enabled_groups: [lighting]
devices:
  - group: lighting
    label: Lamp
    entity_id: "<verified light ID>"
```

Repeat entries for additional measurements, including multiple sensors of the same class. Use unique IDs. Removing a group from `enabled_groups` stops its requests while retaining the configuration. Add its exact key to the `sections` list of each desired `display.periods` entry to show it. For example, append `lighting` to an existing evening list. No new group is visible by default. Keep `climate`, `history` and `energy` for the legacy panels only. Remove those period keys if their panels are unused.


## Measurement selection and upgrades

Saved 0.1.3 options need no new keys. Retain the existing CO₂ ID and history window. Only move a legacy room sensor to a custom label after clearing its old slot. The two original room names apply only to legacy fields.

Omit `measurement` for automatic detection. For sensors with missing device classes, or to check a class, set it to a supported Home Assistant class. A conflicting class makes that reading unavailable or stale. Use `temperature` or `humidity` for indoor or diagnostics, `carbon_dioxide`, `pm1`, `pm25`, `pm10`, `aqi`, `volatile_organic_compounds` or `volatile_organic_compounds_parts` for air quality, `battery` for UPS, purifier or diagnostics, and `power`, `energy` or `voltage` for electricity. Use a verified daily-reset energy sensor for daily consumption. The display preserves the meter's unit and never estimates daily totals. Both the legacy energy switch and the independent electricity group default to off.

A disabled group or one with no mapped devices takes no space. The schedule controls visibility only. A disconnected browser marks prior values stale and clears waiting indicators until the next successful poll.
