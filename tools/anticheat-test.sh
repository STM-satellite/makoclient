#!/usr/bin/env bash
set -euo pipefail

scenarios=()
port=25571
seconds=20
name=Bot
target_name=Target
keep_running=0
skip_world=0
grim_channel=release
mc_version=""
routes_dir=""
vanilla=0
target_seconds=120

while [[ $# -gt 0 ]]; do
  case "$1" in
    --scenarios) IFS=',' read -r -a scenarios <<< "$2"; shift 2 ;;
    --port) port="$2"; shift 2 ;;
    --seconds) seconds="$2"; shift 2 ;;
    --name) name="$2"; shift 2 ;;
    --target-name) target_name="$2"; shift 2 ;;
    --keep-running) keep_running=1; shift ;;
    --skip-world) skip_world=1; shift ;;
    --grim-channel) grim_channel="$2"; shift 2 ;;
    --mc-version) mc_version="$2"; shift 2 ;;
    --routes) routes_dir="$2"; shift 2 ;;
    --vanilla-client) vanilla=1; shift ;;
    --target-seconds) target_seconds="$2"; shift 2 ;;
    *) echo "usage: anticheat-test.sh [--scenarios a,b,c] [--port N] [--seconds N] [--name NAME] [--target-name NAME] [--keep-running] [--skip-world] [--grim-channel release|alpha] [--mc-version 1.21.11] [--routes DIR] [--vanilla-client] [--target-seconds N]" >&2; exit 2 ;;
  esac
done

root="$(cd "$(dirname "$0")/.." && pwd)"
dir="$root/.local/grim-server"
log="$dir/logs/latest.log"
pid_file="$dir/server.pid"
runs="$dir/runs"
routes="$root/tools/anticheat"
modern=0
client_version=()
server_args=()
if [[ -n "$mc_version" && "$mc_version" != 1.8.* ]]; then
  [[ "$mc_version" == 1.21.11 ]] || { echo "only 1.21.11 has a modern client; got $mc_version" >&2; exit 2; }
  modern=1
  routes="$root/tools/anticheat-1211"
  client_version=(--game-version 1.21.11)
  server_args=(--mc-version "$mc_version" --ops "Bot,Target,Target2")
fi
world_route="$routes/world.route"
[[ -n "$routes_dir" ]] && routes="$routes_dir"
mkdir -p "$runs"

if [[ ${#scenarios[@]} -eq 0 ]]; then
  [[ "$modern" == 1 ]] || scenarios=(idle walk sprint sprint-jump strafe-circle sneak-edge stairs jump-spam swing)
  for f in "$routes"/scenarios/*.route; do scenarios+=("$(basename "$f" .route)"); done
fi

# The 1.21.11 client reads the block states from Mojang's own data reports. Build them once
# from Mojang's server jar with the official data generator, the way the launcher does.
prepare_minecraft_dir() {
  local mc="$dir/minecraft" ver=1.21.11 reports work meta sha
  reports="$mc/versions/$ver/reports"
  if [[ ! -f "$reports/blocks.json" ]]; then
    echo "generating the $ver data reports with Mojang's data generator"
    work="$dir/report-work"
    rm -rf "$work"; mkdir -p "$work" "$reports"
    meta="$(curl -fsSL https://piston-meta.mojang.com/mc/game/version_manifest_v2.json | jq -r --arg id "$ver" '.versions[] | select(.id == $id) | .url' | tr -d '\r')"
    curl -fsSL "$meta" -o "$work/version.json"
    read -r jar_url sha < <(jq -r '.downloads.server | "\(.url) \(.sha1)"' "$work/version.json" | tr -d '\r')
    curl -fsSL "$jar_url" -o "$work/server.jar"
    echo "$sha  $work/server.jar" | sha1sum -c -
    (cd "$work" && java -DbundlerMainClass=net.minecraft.data.Main -jar server.jar --reports --output out > generator.log 2>&1) \
      || { tail -n 30 "$work/generator.log" >&2; echo "the data generator failed" >&2; exit 1; }
    cp "$work/out/reports/blocks.json" "$work/out/reports/items.json" "$work/out/reports/registries.json" "$reports/"
    rm -rf "$work"
  fi
  export MAKO_MINECRAFT_DIR="$mc"
}
if [[ "$modern" == 1 ]]; then
  prepare_minecraft_dir
  # Per-tick position lines for the flag trace, only when a trace was asked for.
  [[ -n "${MAKO_TICK_TRACE:-}" ]] && export MAKO_BOT_TICKS=1
fi

server_running() {
  [[ -f "$pid_file" ]] || return 1
  local id
  id="$(cat "$pid_file")"
  kill -0 "$id" 2>/dev/null && grep -qaxE 'java|nohup|setsid|nice' "/proc/$id/comm" 2>/dev/null
}

started_here=0
if ! server_running; then
  "$root/tools/grim-server.sh" --background --port "$port" --grim-channel "$grim_channel" "${server_args[@]}"
  started_here=1
fi

target_pid=""
second_pid=""
proxy_pid=""
bot_port="$port"
grim_debug() {
  local player="$1" marker="$2"
  (
    for _ in $(seq 1 18000); do
      tail -n +"$((marker + 1))" "$log" | grep -aqF "]: $player[/" && break
      sleep 0.05
    done
    sleep 0.3
    echo "grim consoledebug $player" >> "$dir/console.in"
  ) >/dev/null 2>&1 &
}
cleanup() {
  if [[ -n "$proxy_pid" ]]; then kill "$proxy_pid" 2>/dev/null || true; fi
  if [[ -n "$target_pid" ]]; then kill "$target_pid" 2>/dev/null || true; fi
  if [[ -n "$second_pid" ]]; then kill "$second_pid" 2>/dev/null || true; fi
  if [[ "$started_here" == 1 && "$keep_running" == 0 ]]; then
    "$root/tools/grim-server.sh" --stop
  elif [[ "$keep_running" == 1 ]]; then
    echo "server left running; stop it with: tools/grim-server.sh --stop"
  fi
}
trap cleanup EXIT

echo "waiting for the server to finish loading"
for ((i = 0; i < 240; i++)); do
  if [[ -f "$log" ]] && grep -q "Done (" "$log"; then break; fi
  if ! server_running; then
    echo "server stopped while starting; see $log; console:" >&2
    tail -n 30 "$root/.local/grim-server/console.log" >&2 2>/dev/null || true
    exit 1
  fi
  sleep 1
done
grep -q "Done (" "$log" 2>/dev/null || { echo "timed out waiting for 'Done' in $log" >&2; exit 1; }

cd "$root"
# CI builds the client once and hands the binary to every shard (MAKO_CLIENT_BIN).
if [[ -n "${MAKO_CLIENT_BIN:-}" && -x "$MAKO_CLIENT_BIN" ]]; then
  exe="$MAKO_CLIENT_BIN"
else
  cargo build -q -p mako-client
  exe="${CARGO_TARGET_DIR:-$root/target}/debug/mako-client"
fi

if [[ "$skip_world" == 0 ]]; then
  echo "building the test world"
  "$exe" --connect "localhost:$port" "${client_version[@]}" --name "$name" --headless --bot-route "$world_route" > "$runs/world.client.log" 2>&1 \
    || { echo "world builder client failed; see $runs/world.client.log" >&2; exit 1; }
  sleep 2
fi

report_of() {
  local marker="$1" player="$2" out="$3" code=0
  "$root/tools/grim-report.sh" --from-line "$marker" --player "$player" > "$out" 2>&1 || code=$?
  local flags checks
  flags="$(sed -n 's/^flags: \([0-9][0-9]*\)$/\1/p' "$out" | head -1)"
  checks="$(sed -n 's/^  \([A-Za-z0-9]*\) *\([0-9][0-9]*\)$/\1=\2/p' "$out" | tr '\n' ' ')"
  echo "${flags:-0}|$checks"
}

known_false_positive() {
  local scenario="$1" bot_flags="$2" tgt_flags="$3" checks="$4" report="$5" item name count sim=0 kb=0
  [[ "$scenario" == kb-web && "$tgt_flags" == 0 && "$bot_flags" -gt 0 ]] || return 1
  for item in $checks; do
    name="${item%%=*}"; count="${item#*=}"
    case "$name" in
      Simulation) sim="$count" ;;
      AntiKB) kb="$count" ;;
      *) return 1 ;;
    esac
  done
  (( sim <= 12 && kb <= 6 && sim + kb == bot_flags )) || return 1
  awk '/^(simulation|antikb) offset: max / { if ($4 + 0 > 0.03) bad = 1 } END { exit bad }' "$report"
}

# Prints one line per Grim flag with the check, the scenario and the route ticks of that second.
# Grim's log has whole seconds only, so the ticks are the bot ticks logged in the same second.
flag_details() {
  local scenario="$1" marker="$2" player="$3" client_log="$4"
  tail -n +"$((marker + 1))" "$log" | LC_ALL=C awk -v scenario="$scenario" -v player="$player" -v client="$client_log" '
    BEGIN {
      while ((getline line < client) > 0) {
        idx = index(line, "bot tick ")
        if (idx == 0 || substr(line, 1, 1) != "[") continue
        at = substr(line, 13, 8)
        rest = substr(line, idx + 9)
        split(rest, w, " ")
        tick = w[1] + 0
        if (!(at in lo) || tick < lo[at]) lo[at] = tick
        if (!(at in hi) || tick > hi[at]) hi[at] = tick
      }
    }
    {
      if (!match($0, /^\[[0-9][0-9]:[0-9][0-9]:[0-9][0-9]\] \[[^]]*\]: .* failed [^ ]+ \(x[0-9]+\)/)) next
      line = $0
      at = substr(line, 2, 8)
      i = index(line, " failed ")
      head = substr(line, 1, i - 1)
      n = split(head, hw, " ")
      if (hw[n] != player) next
      body = substr(line, i + 8)
      split(body, bw, " ")
      detail = body
      sub(/^[^ ]+ \(x[0-9]+\) */, "", detail)
      gsub(/[^\x20-\x7E]+/, ">", detail)
      ticks = (at in lo) ? (lo[at] "-" hi[at]) : "unknown"
      shown++
      if (shown > 40) next
      printf "GRIM FLAG check=%s scenario=%s player=%s time=%s ticks=%s %s\n", bw[1], scenario, player, at, ticks, detail
    }'
}

exit_code=0
rows=()
for scenario in "${scenarios[@]}"; do
  echo "scenario: $scenario"
  route_file="$routes/scenarios/$scenario.route"
  target_route=""
  second_route=""
  if [[ -f "$route_file" ]]; then
    target_key="$(sed -n 's/^#[[:space:]]*target:[[:space:]]*\([^[:space:]]*\).*/\1/p' "$route_file" | head -1)"
    [[ -n "$target_key" ]] && target_route="$routes/targets/$target_key.route"
    second_key="$(sed -n 's/^#[[:space:]]*target2:[[:space:]]*\([^[:space:]]*\).*/\1/p' "$route_file" | head -1)"
    [[ -n "$second_key" ]] && second_route="$routes/targets/$second_key.route"
  fi
  marker="$(wc -l < "$log")"
  if [[ -n "${MAKO_LAG_PROXY:-}" ]]; then
    bot_port=$((port + 1))
    python3 -I -u "$root/tools/grim-lag-proxy.py" --listen "$bot_port" --to "$port" --mode "$MAKO_LAG_PROXY" > "$runs/$scenario.proxy.log" 2>&1 &
    proxy_pid=$!
    sleep 1
  fi
  grim_debug "$name" "$marker"
  start_targets() {
    if [[ -n "$target_route" ]]; then
      "$exe" --connect "localhost:$port" "${client_version[@]}" --name "$target_name" --headless --bot-route "$target_route" --seconds "$target_seconds" > "$runs/$scenario.target.log" 2>&1 &
      target_pid=$!
      sleep 6
    fi
    if [[ -n "$second_route" ]]; then
      "$exe" --connect "localhost:$port" "${client_version[@]}" --name "${target_name}2" --headless --bot-route "$second_route" --seconds "$target_seconds" > "$runs/$scenario.target2.log" 2>&1 &
      second_pid=$!
      sleep 6
    fi
  }
  client_exit=0
  if [[ "$vanilla" == 1 ]]; then
    [[ -f "$route_file" ]] || { echo "the vanilla client needs a route file: $route_file" >&2; exit 2; }
    (cd "$root/tools/oracle-189" && { [[ -z "${MAKO_VANILLA_JAVA_HOME:-}" ]] || export JAVA_HOME="$MAKO_VANILLA_JAVA_HOME" PATH="$MAKO_VANILLA_JAVA_HOME/bin:$PATH"; } && exec xvfb-run -a -s "-screen 0 1280x720x24" timeout "${MAKO_VANILLA_TIMEOUT:-2400}" ./gradlew --no-daemon runClient -PgrimPort="$bot_port" -PgrimName="$name" -PgrimRoute="$route_file" -PgrimOut="$runs/$scenario.vanilla.log") > >(head -c 30000000 > "$runs/$scenario.client.log") 2>&1 &
    vanilla_pid=$!
    for ((i = 0; i < 900; i++)); do
      tail -n +"$((marker + 1))" "$log" | grep -qaF "]: $name[/" && break
      kill -0 "$vanilla_pid" 2>/dev/null || break
      sleep 1
    done
    start_targets
    wait "$vanilla_pid" || client_exit=$?
  else
    start_targets
    if [[ -f "$route_file" ]]; then
      "$exe" --connect "localhost:$bot_port" "${client_version[@]}" --name "$name" --headless --bot-route "$route_file" > "$runs/$scenario.client.log" 2>&1 || client_exit=$?
    elif [[ "$modern" == 1 ]]; then
      echo "no route $route_file for the 1.21.11 client" >&2; client_exit=2
    else
      "$exe" --connect "localhost:$port" --name "$name" --headless --bot "$scenario" --seconds "$seconds" > "$runs/$scenario.client.log" 2>&1 || client_exit=$?
    fi
  fi
  if [[ -n "$target_pid" ]]; then
    kill "$target_pid" 2>/dev/null || true
    wait "$target_pid" 2>/dev/null || true
    target_pid=""
  fi
  if [[ -n "$second_pid" ]]; then
    kill "$second_pid" 2>/dev/null || true
    wait "$second_pid" 2>/dev/null || true
    second_pid=""
  fi
  sleep 3
  if [[ -n "$proxy_pid" ]]; then kill "$proxy_pid" 2>/dev/null || true; proxy_pid=""; fi
  [[ -n "${MAKO_KEEP_GRIM_LOG:-}" ]] && tail -n +"$((marker + 1))" "$log" > "$runs/$scenario.grim.log"

  bot="$(report_of "$marker" "$name" "$runs/$scenario.report.txt")"
  tgt="0|"
  [[ -n "$target_route" ]] && tgt="$(report_of "$marker" "$target_name" "$runs/$scenario.target-report.txt")"
  bot_flags="${bot%%|*}"; bot_checks="${bot#*|}"
  tgt_flags="${tgt%%|*}"; tgt_checks="${tgt#*|}"
  if [[ -n "$second_route" ]]; then
    second="$(report_of "$marker" "${target_name}2" "$runs/$scenario.target2-report.txt")"
    tgt_flags=$((tgt_flags + ${second%%|*}))
    for item in ${second#*|}; do tgt_checks="$tgt_checks ${target_name}2:$item"; done
  fi
  actions="$(sed -n 's/^route actions: //p' "$runs/$scenario.client.log" | head -1)"

  # A route can name lines its client log must contain: `# expect-log: text` (fixed string).
  missing=""
  if [[ -f "$route_file" && "$client_exit" == 0 ]]; then
    while IFS= read -r expected; do
      [[ -z "$expected" ]] && continue
      grep -aqF -- "$expected" "$runs/$scenario.client.log" || missing="$missing [$expected]"
    done < <(sed -n 's/^#[[:space:]]*expect-log:[[:space:]]*//p' "$route_file")
  fi

  if [[ "$client_exit" != 0 ]]; then
    status="CLIENT_ERROR"; exit_code=2
  elif [[ -n "$missing" ]]; then
    status="MISSING_LOG"; [[ "$exit_code" -lt 1 ]] && exit_code=1
    echo "client log of $scenario lacks:$missing"
  elif (( bot_flags + tgt_flags > 0 )); then
    if known_false_positive "$scenario" "$bot_flags" "$tgt_flags" "$bot_checks" "$runs/$scenario.report.txt"; then
      status="KNOWN (Grim #522)"
    else
      status="FLAGGED"; [[ "$exit_code" -lt 1 ]] && exit_code=1
    fi
  else
    status="clean"
  fi
  if [[ "$modern" == 1 && "$status" == FLAGGED ]]; then
    flag_details "$scenario" "$marker" "$name" "$runs/$scenario.client.log"
    if [[ "$tgt_flags" != 0 ]]; then
      flag_details "$scenario" "$marker" "$target_name" "$runs/$scenario.target.log"
      flag_details "$scenario" "$marker" "${target_name}2" "$runs/$scenario.target2.log"
    fi
  fi
  rows+=("$scenario|$status|$bot_flags|${bot_checks:--}|$tgt_flags|${tgt_checks:--}|${actions:--}")
  if [[ -n "${MAKO_TICK_TRACE:-}" && "$status" == FLAGGED ]]; then
    echo "== $scenario tick trace"
    tail -n +"$((marker + 1))" "$log" | grep -aE " ($name|$target_name) failed " || true
    trace_of="s/^\\[[^T]*T([0-9:]+)Z[^]]*\\] tick trace/\\1 tick trace/"
    grep -a 'tick trace' "$runs/$scenario.client.log" | sed -E "$trace_of" || true
    if [[ "$tgt_flags" != 0 && -f "$runs/$scenario.target.log" ]]; then
      echo "== $scenario target tick trace"
      grep -a 'tick trace' "$runs/$scenario.target.log" | sed -E "$trace_of" || true
    fi
  fi
done

# Raw rows for the shard merge (tools/anticheat-merge.sh).
[[ -n "${MAKO_ANTICHEAT_ROWS:-}" ]] && printf '%s\n' "${rows[@]}" > "$MAKO_ANTICHEAT_ROWS"
echo
{
  echo "SCENARIO|STATUS|BOT_FLAGS|BOT_CHECKS|TARGET_FLAGS|TARGET_CHECKS|ACTIONS"
  printf '%s\n' "${rows[@]}"
} | column -t -s '|'
echo
for row in "${rows[@]}"; do
  IFS='|' read -r scenario status _ <<< "$row"
  [[ "$status" == FLAGGED || "$status" == KNOWN* ]] || continue
  for report in "$runs/$scenario.report.txt" "$runs/$scenario.target-report.txt" "$runs/$scenario.target2-report.txt"; do
    if [[ -f "$report" ]] && grep -q '^flags: [1-9]' "$report"; then
      echo "== $(basename "$report")"
      cat "$report"
      echo
    fi
  done
  if [[ -f "$runs/$scenario.client.log" ]]; then
    echo "== $scenario.client.log, knockback lines"
    grep -a 'knockback at route tick' "$runs/$scenario.client.log" | head -n 300 || true
    echo
  fi
done
echo "per-scenario client logs and reports: $runs"
exit "$exit_code"
