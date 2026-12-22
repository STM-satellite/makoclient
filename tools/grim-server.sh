#!/usr/bin/env bash
set -euo pipefail

port=25571
mc_override=""
background=0
update=0
stop=0
ops="Bot,Target"
grim_channel="${MAKO_GRIM_CHANNEL:-release}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --ops) ops="$2"; shift 2 ;;
    --port) port="$2"; shift 2 ;;
    --mc-version) mc_override="$2"; shift 2 ;;
    --grim-channel) grim_channel="$2"; shift 2 ;;
    --background) background=1; shift ;;
    --update) update=1; shift ;;
    --stop) stop=1; shift ;;
    *) echo "usage: grim-server.sh [--port N] [--mc-version V|latest] [--background] [--update] [--stop] [--ops A,B] [--grim-channel release|alpha]" >&2; exit 2 ;;
  esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$root/.local/grim-server"
pid_file="$dir/server.pid"
lock_file="$dir/versions.json"
log="$dir/logs/latest.log"
ua="mako-client-tools (local anticheat test server)"

for tool in curl jq java sha256sum sha512sum; do
  command -v "$tool" >/dev/null || { echo "missing required tool: $tool" >&2; exit 1; }
done

running_pid() {
  [[ -f "$pid_file" ]] || return 1
  local id
  id="$(cat "$pid_file")"
  if kill -0 "$id" 2>/dev/null && grep -qa java "/proc/$id/comm" 2>/dev/null; then
    echo "$id"
    return 0
  fi
  rm -f "$pid_file"
  return 1
}

if [[ "$stop" == 1 ]]; then
  if id="$(running_pid)"; then
    kill "$id"
    for _ in $(seq 1 60); do kill -0 "$id" 2>/dev/null || break; sleep 0.5; done
    kill -9 "$id" 2>/dev/null || true
    rm -f "$pid_file"
    echo "grim server stopped (pid $id)"
  else
    echo "grim server is not running"
  fi
  exit 0
fi

if id="$(running_pid)"; then
  echo "grim server already running (pid $id). Stop it with: tools/grim-server.sh --stop" >&2
  exit 1
fi

case "$grim_channel" in
  release) grim_types='["release"]' ;;
  alpha) grim_types='["release","beta","alpha"]' ;;
  *) echo "--grim-channel must be release or alpha" >&2; exit 2 ;;
esac

mkdir -p "$dir/plugins"
cd "$dir"

fetch() { curl -fsSL -A "$ua" "$@"; }

wanted_mc="${mc_override:-1.8.8}"
if [[ -f "$lock_file" && "$update" == 0 && "$(jq -r '.minecraft' "$lock_file")" == "$wanted_mc" && "$(jq -r '.grim_channel // "release"' "$lock_file")" == "$grim_channel" ]]; then
  lock="$(cat "$lock_file")"
else
  echo "resolving versions"
  grim_all="$(fetch 'https://api.modrinth.com/v2/project/grimac/version?loaders=%5B%22paper%22%5D')"
  grim_games="$(printf '%s' "$grim_all" | jq -c --argjson t "$grim_types" '[.[] | select(.version_type as $v | $t | index($v))][0].game_versions // empty')"
  [[ -n "$grim_games" ]] || { echo "no GrimAC release found on Modrinth" >&2; exit 1; }
  if [[ "$wanted_mc" != latest ]]; then
    printf '%s' "$grim_games" | jq -e --arg v "$wanted_mc" 'index($v)' >/dev/null || { echo "GrimAC release does not list Minecraft $wanted_mc" >&2; exit 1; }
    mc="$wanted_mc"
  else
    paper_versions="$(fetch https://fill.papermc.io/v3/projects/paper | jq -r '.versions | to_entries[] | .value[] | select(contains("-") | not)')"
    mc=""
    while read -r v; do
      if printf '%s' "$grim_games" | jq -e --arg v "$v" 'index($v)' >/dev/null; then mc="$v"; break; fi
    done <<< "$paper_versions"
    [[ -n "$mc" ]] || { echo "no Paper version matches the GrimAC release" >&2; exit 1; }
  fi
  build="$(fetch "https://fill.papermc.io/v3/projects/paper/versions/$mc/builds/latest")"
  channel="$(printf '%s' "$build" | jq -r '.channel')"
  [[ "$channel" == "STABLE" ]] || { echo "latest Paper $mc build is $channel, not STABLE" >&2; exit 1; }
  lock="$(printf '%s' "$build" | jq --arg mc "$mc" --arg ch "$grim_channel" '{minecraft: $mc, grim_channel: $ch, paper: {build: .id, filename: .downloads["server:default"].name, url: .downloads["server:default"].url, sha256: .downloads["server:default"].checksums.sha256}, plugins: []}')"
  slugs=(grimac viaversion viabackwards viarewind)
  [[ "$mc" == 1.8.* || "$mc" == 1.21.11 ]] && slugs=(grimac)
  for slug in "${slugs[@]}"; do
    versions="$(fetch "https://api.modrinth.com/v2/project/$slug/version?loaders=%5B%22paper%22%5D&game_versions=%5B%22$mc%22%5D")"
    if [[ "$slug" == grimac ]]; then
      pick="$(printf '%s' "$versions" | jq -c --argjson t "$grim_types" '[.[] | select(.version_type as $v | $t | index($v))][0] // empty')"
    else
      pick="$(printf '%s' "$versions" | jq -c '([.[] | select(.version_type == "release")][0]) // ([.[] | select(.version_type == "beta")][0]) // empty')"
    fi
    [[ -n "$pick" ]] || { echo "no release or beta of $slug for paper $mc on Modrinth" >&2; exit 1; }
    entry="$(printf '%s' "$pick" | jq --arg slug "$slug" '(.files | map(select(.primary))[0] // .files[0]) as $f | {slug: $slug, version: .version_number, filename: $f.filename, url: $f.url, sha512: $f.hashes.sha512}')"
    lock="$(printf '%s' "$lock" | jq --argjson e "$entry" '.plugins += [$e]')"
  done
fi

paper_name="$(printf '%s' "$lock" | jq -r '.paper.filename')"
paper_url="$(printf '%s' "$lock" | jq -r '.paper.url')"
paper_sha="$(printf '%s' "$lock" | jq -r '.paper.sha256')"
mc="$(printf '%s' "$lock" | jq -r '.minecraft')"

if [[ ! -f server.jar || ! -f server.jar.sha256 || "$(cat server.jar.sha256)" != "$paper_sha" || "$(sha256sum server.jar | cut -d' ' -f1)" != "$paper_sha" ]]; then
  echo "downloading $paper_name"
  fetch "$paper_url" -o server.jar
  if [[ "$(sha256sum server.jar | cut -d' ' -f1)" != "$paper_sha" ]]; then
    rm -f server.jar
    echo "sha256 mismatch for $paper_name" >&2
    exit 1
  fi
  echo "$paper_sha" > server.jar.sha256
fi

while read -r entry; do
  name="$(printf '%s' "$entry" | jq -r '.filename')"
  url="$(printf '%s' "$entry" | jq -r '.url')"
  sha="$(printf '%s' "$entry" | jq -r '.sha512')"
  if [[ ! -f "plugins/$name" || "$(sha512sum "plugins/$name" | cut -d' ' -f1)" != "$sha" ]]; then
    echo "downloading $name"
    fetch "$url" -o "plugins/$name"
    if [[ "$(sha512sum "plugins/$name" | cut -d' ' -f1)" != "$sha" ]]; then
      rm -f "plugins/$name"
      echo "sha512 mismatch for $name" >&2
      exit 1
    fi
  fi
  prefix="${name%%-[0-9]*}"
  for other in plugins/"$prefix"-*.jar; do
    [[ -e "$other" && "$other" != "plugins/$name" ]] && rm -f "$other"
  done
done < <(printf '%s' "$lock" | jq -c '.plugins[]')
for jar in plugins/*.jar; do
  [[ -e "$jar" ]] || continue
  printf '%s' "$lock" | jq -e --arg f "${jar#plugins/}" '.plugins | map(.filename) | index($f)' >/dev/null || rm -f "$jar"
done
printf '%s\n' "$lock" > "$lock_file"

if ! grep -q "eula=true" eula.txt 2>/dev/null; then
  if [[ "${MAKO_ACCEPT_EULA:-}" != "1" ]]; then
    echo "Running a server requires accepting the Minecraft EULA (https://aka.ms/MinecraftEULA)." >&2
    echo "Re-run with MAKO_ACCEPT_EULA=1 if you accept it." >&2
    exit 1
  fi
  echo "eula=true" > eula.txt
fi

set_property() {
  local key="$1" value="$2"
  touch server.properties
  if grep -q "^[[:space:]]*${key}[[:space:]]*=" server.properties; then
    sed -i "s|^[[:space:]]*${key}[[:space:]]*=.*|${key}=${value}|" server.properties
  else
    echo "${key}=${value}" >> server.properties
  fi
}

set_property server-port "$port"
set_property online-mode false
set_property allow-flight false
set_property spawn-protection 0
set_property generate-structures false
set_property view-distance 6
set_property simulation-distance 6
set_property difficulty peaceful
set_property spawn-monsters false
set_property spawn-animals false
set_property spawn-npcs false
set_property gamemode survival
set_property force-gamemode true
set_property enforce-secure-profile false
set_property white-list false
set_property enforce-whitelist false
set_property motd "Mako Grim test server"
set_property server-ip 127.0.0.1

offline_uuid() {
  local h v6 v8
  h="$(printf 'OfflinePlayer:%s' "$1" | md5sum | cut -c1-32)"
  v6=$(( (0x${h:12:2} & 0x0f) | 0x30 ))
  v8=$(( (0x${h:16:2} & 0x3f) | 0x80 ))
  printf '%s-%s-%02x%s-%02x%s-%s' "${h:0:8}" "${h:8:4}" "$v6" "${h:14:2}" "$v8" "${h:18:2}" "${h:20:12}"
}

ops_json="["
ops_sep=""
IFS=',' read -r -a op_names <<< "$ops"
for op_name in "${op_names[@]}"; do
  ops_json+="${ops_sep}{\"uuid\":\"$(offline_uuid "$op_name")\",\"name\":\"${op_name}\",\"level\":4,\"bypassesPlayerLimit\":false}"
  ops_sep=","
done
printf '%s]\n' "$ops_json" > ops.json
if [[ "$mc" == 1.8.* ]]; then
  set_property level-type FLAT
  flat_settings='3;minecraft:bedrock,127*minecraft:stone,2*minecraft:dirt,minecraft:grass;1;'
else
  set_property level-type minecraft:flat
  flat_settings='{"biome":"minecraft:plains","features":false,"lakes":false,"layers":[{"block":"minecraft:bedrock","height":1},{"block":"minecraft:stone","height":127},{"block":"minecraft:dirt","height":2},{"block":"minecraft:grass_block","height":1}],"structure_overrides":[]}'
fi
set_property generator-settings "$flat_settings"
if [[ "$(cat world.profile 2>/dev/null || true)" != "$flat_settings" ]]; then
  rm -rf world world_nether world_the_end
  printf '%s\n' "$flat_settings" > world.profile
fi

java_args=(-Xms512M -Xmx1G)
if [[ "$mc" == 1.8.* ]]; then
  set_property use-native-transport false
  java_args+=(--add-opens java.base/java.nio=ALL-UNNAMED --add-opens java.base/java.lang=ALL-UNNAMED)
fi
java_args+=(-jar server.jar nogui)

wait_for_log() {
  local pattern="$1" pid="$2" seconds="$3" i
  for ((i = 0; i < seconds * 2; i++)); do
    if ! kill -0 "$pid" 2>/dev/null; then
      echo "server exited early; see $log, or run without --background to see the console" >&2
      return 1
    fi
    if [[ -f "$log" ]] && grep -q "$pattern" "$log"; then return 0; fi
    sleep 0.5
  done
  echo "timed out after ${seconds}s waiting for '$pattern' in $log" >&2
  return 1
}

grim_config="$dir/plugins/GrimAC/config.yml"
if [[ ! -f "$grim_config" ]]; then
  echo "first start: generating GrimAC config"
  rm -f "$log"
  nice -n 10 java "${java_args[@]}" </dev/null >/dev/null 2>&1 &
  gen_pid=$!
  echo "$gen_pid" > "$pid_file"
  ok=1
  wait_for_log "Done (" "$gen_pid" 240 || ok=0
  if [[ "$ok" == 1 ]]; then
    for _ in $(seq 1 60); do [[ -f "$grim_config" ]] && break; sleep 0.5; done
  fi
  kill "$gen_pid" 2>/dev/null || true
  wait "$gen_pid" 2>/dev/null || true
  rm -f "$pid_file"
  [[ "$ok" == 1 && -f "$grim_config" ]] || { echo "GrimAC did not create $grim_config (see $log)" >&2; exit 1; }
fi

set_yaml() {
  local file="$1" section="$2" key="$3" value="$4" tmp
  tmp="$(mktemp)"
  awk -v section="$section" -v key="$key" -v value="$value" '
    BEGIN { in_section = (section == ""); done = 0 }
    {
      if (!done) {
        if (section != "") {
          if ($0 == section ":" || $0 ~ ("^" section ":[ \t\r]*$")) { in_section = 1; print; next }
          if (in_section && $0 ~ /^[^ \t#\r]/) in_section = 0
        }
        pat = (section != "") ? ("^[ \t]+" key ":[ \t]*[^ \t\r]") : ("^" key ":[ \t]*[^ \t\r]")
        if (in_section && $0 ~ pat) {
          match($0, /^[ \t]*/)
          print substr($0, 1, RLENGTH) key ": " value
          done = 1
          next
        }
      }
      print
    }
    END { if (!done) exit 3 }
  ' "$file" > "$tmp" || { rm -f "$tmp"; echo "key '$key' (section '$section') not found in $file; the GrimAC config layout changed" >&2; exit 1; }
  cat "$tmp" > "$file"
  rm -f "$tmp"
}

set_yaml "$grim_config" verbose print-to-console true
set_yaml "$grim_config" alerts print-to-console true
set_yaml "$grim_config" "" check-for-updates false
set_yaml "$grim_config" "" packet-spam-threshold 1000000
set_yaml "$grim_config" Simulation immediate-setback-threshold -1
set_yaml "$grim_config" Simulation max-advantage -1

punish="$dir/plugins/GrimAC/punishments.yml"
sed -i -E '/^[[:space:]]*-[[:space:]]*"[0-9]+:[0-9]+[[:space:]]+(kick|ban|tempban|ipban)([[:space:]]|")/d; s/^([[:space:]]*-[[:space:]]*")[0-9]+:[0-9]+([[:space:]]+\[alert\]")/\11:1\2/' "$punish"

if [[ -f spigot.yml ]]; then
  sed -i -E 's/^([[:space:]]+)enable-spam-exclusions:.*/\1enable-spam-exclusions: true/; s/^([[:space:]]+)-[[:space:]]*\/skill[[:space:]]*$/\1- \//' spigot.yml
fi

if [[ "$background" == 1 ]]; then
  rm -f "$log"
  : > "$dir/console.in"
  nohup setsid nice -n 10 java -Djline.terminal=jline.UnsupportedTerminal "${java_args[@]}" < <(exec tail -n +1 -F "$dir/console.in" 2>/dev/null) >"$dir/console.log" 2>&1 &
  started=$!
  echo "$started" > "$pid_file"
  for _ in $(seq 1 100); do
    grep -qax java "/proc/$started/comm" 2>/dev/null && break
    kill -0 "$started" 2>/dev/null || break
    sleep 0.1
  done
  echo "grim server $mc starting on port $port (pid $(cat "$pid_file")), log $log"
else
  exec nice -n 10 java "${java_args[@]}"
fi
