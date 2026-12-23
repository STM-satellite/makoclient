#!/bin/bash
# usage: scene-shots-189.sh SCENARIO_DIR OUT_DIR [CLIENT_BINARY]
# Renders our side of the real-client screenshot scenarios (crates/mako-difftest/scenarios/1.8.9-shots):
# for each scenario it starts tools/scene-fixture-server.py and joins mako-client to it under Xvfb with the
# software Vulkan driver, saving OUT_DIR/<scenario>-<step>.png. Run it on the Proxmox runner container
# (LXC 110), never on the laptop. MAKO_CONFIG_DIR may hold an options.txt (particles, fov, ...); a scenario's
# "clouds": false and "view_distance" are applied on top of it. Needs MAKO_MINECRAFT_DIR with the 1.8.9 files (default ~/.minecraft).
set -u
dir=$1; out=$2
root=$(cd "$(dirname "$0")/.." && pwd)
client=${3:-$root/target/debug/mako-client}
mkdir -p "$out"
export MAKO_MINECRAFT_DIR=${MAKO_MINECRAFT_DIR:-$HOME/.minecraft}
export MAKO_WINDOW_SIZE=854x480
export VK_ICD_FILENAMES=${VK_DRIVER_FILES:-/usr/share/vulkan/icd.d/lvp_icd.json}
port=25590
for scenario in "$dir"/*.json; do
  name=$(basename "$scenario" .json)
  # Scenario options (clouds, view_distance) go into a copy of the options file of MAKO_CONFIG_DIR.
  scen_cfg=$(mktemp -d)
  python3 - "$scenario" "${MAKO_CONFIG_DIR:-}" "$scen_cfg" <<'PY'
import json, os, sys
scenario, base, target = sys.argv[1:4]
lines = []
if base and os.path.exists(os.path.join(base, "options.txt")):
    lines = open(os.path.join(base, "options.txt")).read().splitlines()
data = json.load(open(scenario))
override = {}
if data.get("clouds") is False:
    override["renderClouds"] = "false"
if data.get("view_distance"):
    override["renderDistance"] = str(data["view_distance"])
if "fancy" in data:
    override["fancyGraphics"] = "true" if data["fancy"] else "false"
if "ao" in data:
    override["ao"] = str(data["ao"])
lines = [l for l in lines if l.split(":", 1)[0] not in override]
lines += [f"{k}:{v}" for k, v in override.items()]
open(os.path.join(target, "options.txt"), "w").write("\n".join(lines) + "\n")
PY
  # SCENE_STATE_DIR holds the real run's traces (<scenario>.json): their probed light is served as it is.
  SCENE_STATE=${SCENE_STATE_DIR:+$SCENE_STATE_DIR/$name.json} \
    python3 "$root/tools/scene-fixture-server.py" $port "$scenario" > "$out/$name.server.log" 2>&1 &
  server=$!
  sleep 1
  MAKO_CONFIG_DIR=$scen_cfg xvfb-run -a -s "-screen 0 854x480x24" nice -n 10 timeout 180 \
    "$client" --connect 127.0.0.1:$port --capture "$out/$name-view.png" --capture-after "${FRAMES:-240}" \
    > "$out/$name.client.log" 2>&1
  rm -rf "$scen_cfg"
  kill $server 2>/dev/null
  wait $server 2>/dev/null
  echo "$name: $( [ -f "$out/$name-view.png" ] && echo saved || echo FAILED )"
done
