"""Optional Docker integration test. Requires Python 3, PyYAML and a local Docker engine.

Run from the repo root after docker build --platform linux/arm64 -t magic-mirror:ha-test .
No connection to Home Assistant. The disposable internal network has no published ports.
"""

import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import time

import yaml


IMAGE = os.getenv("IMAGE", "magic-mirror:ha-test")
ARCH = os.getenv("ARCH", "arm64")
PLATFORM = f"linux/{ARCH}"
PYTHON = "python:3.13-alpine"
NETWORK = f"mirror-test-{os.getpid()}"
PEER = ["--network", NETWORK, "--ip", "172.30.32.2"]
MOCK = """
import datetime
import http.server
import json

class Core(http.server.BaseHTTPRequestHandler):
    brightness = 128

    def do_POST(self):
        assert self.headers.get("Authorization") == "Bearer fixture-token"
        assert self.path == "/core/api/services/light/turn_on"
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert body == {"entity_id": "light.fixture", "brightness_pct": 75}
        Core.brightness = 191
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"[]")

    def do_GET(self):
        assert self.headers.get("Authorization") == "Bearer fixture-token"
        now = datetime.datetime.now(datetime.timezone.utc)
        if self.path.startswith("/core/api/states/sensor."):
            entity = self.path.split("/")[-1]
            assert not entity.endswith(("power", "energy"))
            response = {
                "state": "45", "entity_id": entity, "last_updated": now.isoformat(),
                "attributes": {"latitude": 10, "private": "test-only"}
            }
        elif self.path == "/core/api/states/light.fixture":
            response = {"entity_id": "light.fixture", "state": "on", "last_updated": (now-datetime.timedelta(hours=3)).isoformat(),
                        "attributes": {"brightness": Core.brightness, "supported_color_modes": ["brightness"]}}
        else:
            assert self.path.startswith("/core/api/history/period/")
            assert "filter_entity_id=sensor.example_co2" in self.path
            assert "skip_initial_state" not in self.path
            response = [[
                {"state": "820", "last_changed": (now-datetime.timedelta(minutes=i)).isoformat()}
                for i in [8, 16]
            ]]
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps(response).encode())

http.server.HTTPServer(("0.0.0.0", 80), Core).serve_forever()
"""


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True).strip()


def request(endpoint):
    url = "http://mirror:8099/" + endpoint
    return f"import urllib.request; print(urllib.request.urlopen({url!r}, timeout=3).read().decode())"


def check(path, containers):
    config = yaml.safe_load(Path("magic_mirror/config.yaml").read_text())
    assert config["environment"]["MIRROR_MODE"] == "app"
    assert config["ingress_port"] == 8099 and config["homeassistant_api"]
    assert not any(config.get(k) for k in ("ports", "host_network", "privileged", "map", "docker_api"))
    options = config["options"]
    options["display"]["pixel_art"].update(enabled=True, scenes=["woods_cabin"], fps=6)
    options["display"]["periods"][0]["sections"].append("pixel_art")
    # Simulate an enabled pre-0.1.2 calendar without a server URL.
    options["calendar"].pop("url")
    options["calendar"].update(enabled=True, username="fixture")
    options["caldav_password"] = "mock-password"
    options["open_meteo"] = False
    options["home_assistant"]["enabled"] = True
    for field in ("living_temperature", "living_humidity", "co2", "air_quality",
                  "second_room_temperature", "second_room_humidity"):
        options["home_assistant"][field] = "sensor.example_" + field
    options["home_assistant"].update(enabled_groups=["lighting"], devices=[
        dict(group="lighting", label="Lamp", entity_id="light.fixture"),
        dict(group="electricity", label="Meter", entity_id="sensor.fixture_power", measurement="power"),
    ])
    options["home_assistant"]["controls"].update(enabled=True, lighting=True)
    (path / "options.json").write_text(json.dumps(options))

    proxy = docker("run", "-d", *PEER, "--network-alias", "supervisor", PYTHON, "python", "-c", MOCK)
    containers.append(proxy)
    time.sleep(1)
    app = docker(
        "run", "-d", "--platform", PLATFORM, "--network", NETWORK, "--ip", "172.30.32.3", "--network-alias", "mirror",
        "--init", "-v", f"{path}:/data", "-e", "MIRROR_MODE=app", "-e", "SUPERVISOR_TOKEN=fixture-token", IMAGE,
    )
    containers.append(app)

    def get(endpoint):
        return docker("exec", proxy, "python", "-c", request(endpoint))

    time.sleep(2)
    print("Mock App usage:", docker("stats", "--no-stream", "--format", "{{.MemUsage}}", app))
    body = get("api/v1/dashboard")
    data = json.loads(body)
    assert data["pixel_art"] == dict(scenes=["woods_cabin"], fps=6, seasonal=True,
                                     start="12-01", end="01-06")
    assert "pixel_art" in data["periods"][0]["sections"]
    assert "christmas.js" in get("assets/pixel-art.js")
    assert "woods_cabin" in get("assets/christmas.js")
    assert data["providers"]["home_assistant"] == "fresh"
    assert data["providers"]["calendar"] == "unavailable"
    home = data["home_assistant"]
    assert home["history_outcome"] == "success" and not home["pending"]
    assert "forecast" not in data["enabled"] and "co2" in home["enabled"]
    assert len(home["devices"]) == 1 and home["devices"][0]["reading"]["value"] == "On · 50%"
    assert "control" not in home["devices"][0] and "light" not in home["devices"][0]["reading"]
    assert "light.fixture" not in body
    # Only the synthetic Supervisor peer has this address on the internal network.
    docker("exec", proxy, "python", "-c", """
import json
from urllib.request import Request, urlopen
root = "http://mirror:8099/api/v1/"
headers = {"X-Remote-User-Id": "fixture", "X-Forwarded-Host": "example.test",
           "X-Forwarded-Proto": "https", "Origin": "https://example.test",
           "X-Mirror-Control": "1", "Content-Type": "application/json"}
def device():
    with urlopen(Request(root + "dashboard", headers=headers), timeout=5) as r:
        return json.load(r)["home_assistant"]["devices"][0]
lamp = device()
key, seconds = lamp["control"]
assert seconds == 15 and lamp["reading"]["light"]["dimmable"]
with urlopen(Request(root + "lighting/" + key, headers=headers,
                     data=b'{"brightness_pct":75}'), timeout=10) as r:
    assert r.status == 204
assert device()["reading"]["light"]["percent"] == 75
""")
    bars = home["history"]
    assert len(bars) in (3, 4) and all(bar["ppm"] == 820 for bar in bars)
    assert all(b["time"] - a["time"] == 300 for a, b in zip(bars, bars[1:]))
    assert len(data["home_assistant"]["readings"]) == 6
    assert "fixture-token" not in body and "test-only" not in body
    assert "./assets/style.css" in get("") and "renderIndoor" in get("assets/app.js")
    assert get("api/v1/calendars") == "[]"
    direct = (
        "exec 3<>/dev/tcp/127.0.0.1/8099; "
        r'printf "GET / HTTP/1.1\r\nHost: local\r\nX-Forwarded-For: 172.30.32.2\r\n\r\n" >&3; '
        "head -1 <&3"
    )
    assert "403" in docker("exec", app, "bash", "-c", direct)
    docker("stop", app)
    logs = subprocess.check_output(["docker", "logs", app], stderr=subprocess.STDOUT, text=True)
    assert "provider=calendar error=invalid_configuration" in logs and "calendar.url" in logs
    assert "mock-password" not in logs
    assert "event=stopped" in logs and "fixture-token" not in logs
    # The stopped app owns the 0600 file. Inspect Docker's tar stream without
    # opening the bind-mounted file as the runner or extracting a host copy.
    archive = subprocess.check_output(["docker", "cp", f"{app}:/data/snapshot.json", "-"])
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        snapshot = tar.getmember("snapshot.json")
        assert snapshot.isfile() and snapshot.mode == 0o600, oct(snapshot.mode)
        assert b"fixture-token" not in tar.extractfile(snapshot).read()

    docker("rm", "-f", proxy)
    containers.remove(proxy)
    docker("start", app)
    time.sleep(1)
    health = docker("run", "--rm", *PEER, PYTHON, "python", "-c", request("api/v1/health"))
    result = json.loads(health)
    assert result["status"] == "ok" and result["providers"]["home_assistant"] == "stale"
    assert result["providers"]["history"] == "stale"
    docker("stop", app)


if __name__ == "__main__":
    # Each native CI job loads a single architecture, including on classic Docker.
    flags = [] if os.getenv("GITHUB_ACTIONS") else ["--platform", PLATFORM]
    info = json.loads(docker("image", "inspect", *flags, IMAGE))[0]
    assert info["Os"] == "linux" and info["Architecture"] == ARCH
    labels = info["Config"]["Labels"]
    version = yaml.safe_load(Path("magic_mirror/config.yaml").read_text())["version"]
    assert labels["io.hass.arch"] == {"arm64":"aarch64","amd64":"amd64"}[ARCH]
    assert labels["io.hass.type"] == "app"
    assert labels["io.hass.version"] == labels["org.opencontainers.image.version"] == version
    assert labels["org.opencontainers.image.source"] == "https://github.com/david-hajnal/mushroom"
    assert labels["org.opencontainers.image.revision"] == os.getenv("REVISION","local")
    print(PLATFORM, "image bytes", info["Size"])
    standalone = docker("run", "-d", "--platform", PLATFORM, "--network", "none", IMAGE)
    try:
        # Verify the executable independently of the manifest and emulation layer.
        machine = docker("exec", standalone, "od", "-An", "-tu2", "-j18", "-N2",
                         "/usr/local/bin/magic-mirror")
        assert machine == {"arm64": "183", "amd64": "62"}[ARCH]
        time.sleep(2)
        assert "200 OK" in docker("exec", standalone, "bash", "-c",
            r'exec 3<>/dev/tcp/127.0.0.1/3000; printf "GET /api/v1/health HTTP/1.0\r\n\r\n" >&3; head -1 <&3')
    finally:
        docker("rm", "-f", standalone)
    ids = []
    with tempfile.TemporaryDirectory() as directory:
        docker("network", "create", "--internal", "--subnet", "172.30.32.0/28", NETWORK)
        try:
            check(Path(directory), ids)
        finally:
            for container in reversed(ids):
                subprocess.run(["docker", "rm", "-f", container], stdout=subprocess.DEVNULL, check=False)
            docker("network", "rm", NETWORK)
    print(PLATFORM, "App smoke test passed")
