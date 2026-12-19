#!/bin/sh
# Owner-run, inside an already authorized HA terminal. No files written.
set +x
set -eu
case "${1:-}" in
  "") ids=false ;;
  --local-ids) ids=true ;;
  *) echo "Usage: sh -s -- [--local-ids]" >&2; exit 2 ;;
esac
command -v curl >/dev/null && command -v jq >/dev/null && [ -n "${SUPERVISOR_TOKEN:-}" ] || {
  echo "Use Developer Tools in Home Assistant. This terminal lacks curl, jq or Core access." >&2
  exit 1
}
printf 'Authorization: Bearer %s\n' "$SUPERVISOR_TOKEN" |
  curl -q --fail --silent --show-error --max-time 30 --noproxy '*' --header @- http://supervisor/core/api/states |
  jq -es --argjson ids "$ids" '
    if length == 0 then "Core returned no inventory. For HTTP 401/403 use deploy/discover-ha.jinja in Developer Tools → Template. No permission changes needed.\n" | halt_error(1)
    elif length != 1 or (.[0]|type) != "array" then error("No Core state list") else .[0] end
    | map(select(.entity_id | test("^(light|fan|switch|binary_sensor|sensor)\\.[a-z0-9_]+$"))
        | select((.entity_id | test("^(light|fan)\\."))
            or ((.attributes.device_class // "") | IN("temperature","humidity","carbon_dioxide","pm1","pm25","pm10","aqi","volatile_organic_compounds","volatile_organic_compounds_parts","power","energy","battery","voltage","current","connectivity","problem"))
            or (.entity_id | test("purifier|air_quality|co2|(^|[._])ups([_]|$)|battery|cpu|memory|disk|uptime|network|latency|power|energy")))
        | select(.entity_id | test("latitude|longitude|location|address|gps|geocod|ssid|person|tracker|zone_|_ip$|phone|mobile|tablet|watch_|bluetooth|password|token|secret|camera|speedtest_location";"i") | not))
    | sort_by(.entity_id) | to_entries
    | map(.key as $index | .value | {
        entity: (if $ids then .entity_id else ((.entity_id | split(".")[0]) + " #" + (($index+1)|tostring)) end),
        class: (.attributes.device_class // null),
        unit: (.attributes.unit_of_measurement // null),
        available: (.state | IN("unknown","unavailable","",null) | not)
      })'
