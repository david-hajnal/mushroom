"""Offline cross-file checks. Supervisor performs the definitive schema validation."""
from pathlib import Path
import json
import re
import subprocess
import sys
import tarfile

import yaml


def require(ok, message):
    if not ok:
        raise SystemExit(message)


root = Path("magic_mirror")
files = subprocess.check_output(["git", "ls-files", "-co", "--exclude-standard"], text=True).splitlines()
manifests = [p for p in files if Path(p).name in ("config.yaml", "config.json", "config.yml")]
require(manifests == ["magic_mirror/config.yaml"], "Expected one App manifest")
require(not any(p.startswith(("private/", "data/", "HA_HANDOVER.md")) for p in files), "Private files in Git")
repo = yaml.safe_load(Path("repository.yaml").read_text())
require(repo["url"] == "https://github.com/david-hajnal/mushroom" and repo["name"], "Wrong repository")
app = yaml.safe_load((root / "config.yaml").read_text())
version = app["version"]
require(re.fullmatch(r"(?:0|[1-9]\d*)(?:\.(?:0|[1-9]\d*)){2}", version), "Expected stable SemVer")
if len(sys.argv) > 1:
    require(sys.argv[1] == "v" + version, "Release tag mismatch")
packages = json.loads(subprocess.check_output(["cargo", "metadata", "--locked", "--no-deps", "--format-version=1"]))
require(packages["packages"][0]["version"] == version, "Cargo version mismatch")
require(f'ARG BUILD_VERSION={version}' in Path("Dockerfile").read_text().splitlines(), "Docker version mismatch")
require(f'id="device-right">v{version}<' in Path("static/index.html").read_text(), "UI version mismatch")
require((root / "CHANGELOG.md").read_text().splitlines()[0] == "# " + version, "Changelog mismatch")
require(app["slug"] == root.name and app["image"] == "ghcr.io/david-hajnal/mushroom", "Wrong image or slug")
require(sorted(app["arch"]) == ["aarch64", "amd64"], "Wrong architecture list")
require(app["ingress"] and app["ingress_port"] == 8099 and app["homeassistant_api"], "Ingress or Core disabled")
require(app["environment"] == {"MIRROR_MODE": "app"}, "Wrong mode")
require(not any(app.get(k) for k in ("privileged", "ports", "host_network", "docker_api", "hassio_api", "map")), "Unexpected permissions")


def validate(schema, value):
    if isinstance(schema, dict):
        require(isinstance(value, dict) and value.keys() <= schema.keys(), "Unknown option")
        for key, spec in schema.items():
            if key in value:
                validate(spec, value[key])
            else:
                require(isinstance(spec, str) and spec.endswith("?"), f"Missing {key}")
    elif isinstance(schema, list):
        require(len(schema) == 1 and isinstance(value, list), "Expected list")
        for item in value:
            validate(schema[0], item)
    elif schema.startswith("list("):
        require(value in schema[5:-1].split("|"), "Unknown choice")
    elif schema.startswith(("int(", "float(")):
        low, high = schema.split("(")[1][:-1].split(",")
        require(type(value).__name__ == schema.split("(")[0] and float(low) <= value
                and (not high or value <= float(high)), "Invalid numeric option")
    else:
        require(type(value).__name__ == schema.rstrip("?"), "Invalid option type")


validate(app["schema"], app["options"])
require(app["schema"]["calendar"].get("url") == "str?", "Calendar URL must be optional")
require(app["options"]["calendar"].get("url") == "", "No implicit App calendar endpoint")
require(not app["options"]["home_assistant"]["enabled"], "Private mappings must be opt-in")
require(app["options"]["home_assistant"]["controls"] == {
    "enabled": False, "lighting": False, "auto_close_secs": 15
}, "Lighting must default to passive")
with tarfile.open("target/magic_mirror.tar.gz") as archive:
    local = yaml.safe_load(archive.extractfile("config.yaml"))
    require(local == {k: v for k, v in app.items() if k != "image"}, "Wrong fallback metadata")
    require("Dockerfile" in archive.getnames(), "Missing source build")
print(version)
