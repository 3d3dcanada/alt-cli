#!/usr/bin/env python3
"""Rebuild assets/agents.json from the public ACP agent registry.

Keeps what Alt needs to list and launch agents on Linux: names, versions,
licences, package pins and archive checksums. Review the diff before committing:
a new version or checksum changes what users will run.
"""
import json
import urllib.request
from pathlib import Path

URL = "https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json"
KEEP = ("id", "name", "version", "description", "website", "repository", "license", "distribution")


def main():
    request = urllib.request.Request(URL, headers={"User-Agent": "alt-cli (+https://github.com/3d3dcanada/alt-cli)"})
    with urllib.request.urlopen(request, timeout=30) as response:
        registry = json.load(response)
    agents = []
    for agent in registry["agents"]:
        row = {key: agent[key] for key in KEEP if key in agent}
        distribution = dict(row["distribution"])
        if "binary" in distribution:
            linux = {k: v for k, v in distribution["binary"].items() if k.startswith("linux-")}
            distribution.pop("binary")
            if linux:
                distribution["binary"] = linux
        if not distribution:
            continue
        row["distribution"] = distribution
        agents.append(row)
    path = Path(__file__).resolve().parents[1] / "assets/agents.json"
    path.write_text(json.dumps({"source": URL, "agents": agents}, indent=1, ensure_ascii=False) + "\n")
    print(f"{len(agents)} agents, {path.stat().st_size} bytes")


if __name__ == "__main__":
    main()
