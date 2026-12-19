#!/bin/sh
set -eu
# Substitute a shell function so this test never contacts Core.
curl() {
  read -r header
  [ "$header" = "Authorization: Bearer fixture" ] || exit 1
  printf '%s\n' '[
    {"entity_id":"sensor.private_temperature","state":"23","attributes":{"device_class":"temperature","unit_of_measurement":"°C","latitude":42}},
    {"entity_id":"light.private","state":"unavailable","attributes":{"friendly_name":"private"}},
    {"entity_id":"sensor.gps_temperature","state":"23","attributes":{"device_class":"temperature"}},
    {"entity_id":"sensor.phone_battery","state":"99","attributes":{"device_class":"battery"}},
    {"entity_id":"device_tracker.private","state":"home","attributes":{"device_class":"connectivity"}},
    {"entity_id":"person.private","state":"home","attributes":{}}
  ]'
}
SUPERVISOR_TOKEN=fixture
inventory() { . ./deploy/discover-ha.sh; }
inventory | jq -e 'length == 2 and .[0].available == false and .[1].unit == "°C" and
  (tostring | test("fixture|23|latitude|private|home") | not)' >/dev/null
inventory --local-ids | jq -e 'length == 2 and all(.[]; keys == ["available","class","entity","unit"]) and .[1].entity == "sensor.private_temperature"' >/dev/null

curl() { echo 'curl: (22) HTTP 401' >&2; return 22; }
if message=$(inventory 2>&1); then exit 1; fi
case "$message" in
  *fixture*|*"jq: error"*) exit 1 ;;
  *401*"Developer Tools"*) ;;
  *) exit 1 ;;
esac
