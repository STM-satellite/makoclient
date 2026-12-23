# oracle-1211

Dev-only Fabric mod for the real Minecraft 1.21.11 client. It replays scripted
movement scenarios inside an integrated flat world and records a per-tick trace
that `crates/mako-difftest` replays to check parity of protocol 774.

It mirrors `tools/oracle-189`: same phase machine
(BOOT → WAIT_WORLD → SETUP → WAIT_SETUP → SETTLE → RUN → DONE), same output
shape `{ "scenario": ..., "version": "1.21.11", "ticks": [...] }`, and the same
connection-level packet capture.

## Build inputs

- Minecraft 1.21.11, official Mojang mappings (`loom.officialMojangMappings()`).
  Mojang mappings are used so no Yarn or Legacy Fabric licensing is involved.
- Fabric Loader `>=0.18.0`, Java 21 (toolchain and `options.release = 21`).
- Gradle wrapper: 9.4.0 (shared with oracle-189).
- Fabric Loom `1.13-SNAPSHOT` (`fabric-loom-remap`). If that snapshot ever
  disappears, bump `loom_version` in `gradle.properties` to the current
  `1.x-SNAPSHOT` — do not switch to a pinned old release, Loom snapshots are
  the only published form.

## Running

The Gradle `runClient` config passes two system properties:

- `-Dmako.oracle.scenarios=<dir>` — folder of `*.json` scenario files.
- `-Dmako.oracle.out=<dir>` — trace output folder.

```sh
./gradlew --no-daemon runClient \
  -PoracleScenarios=/abs/path/crates/mako-difftest/scenarios/1.21.11 \
  -PoracleOut=/abs/path/oracle-traces
```

On the headless runner the real client still opens a window, so wrap it in
Xvfb (same as oracle-189):

```sh
xvfb-run -a -s "-screen 0 1280x720x24" timeout 3600 ./gradlew --no-daemon runClient \
  -PoracleScenarios="$root/$SCENARIOS" -PoracleOut="$out"
```

The mod drives the client automatically: it deletes `saves/mako-oracle`,
creates a fresh flat (void preset) integrated world, runs every scenario file
in order, writes `<out>/<scenario>.json`, then stops the client. A line
starting with `[mako-oracle] FAILED` in the log means a scenario did not
complete; no JSON is written for it.

## Scenario format

Same skeleton as oracle-189, with modern block states:

```json
{
  "name": "walk_forward",
  "start": {"x": 0.5, "y": 4.0, "z": 0.5, "yaw": 0.0, "pitch": 0.0},
  "blocks": [{"from": [-6, 3, -6], "to": [6, 3, 60], "state": "minecraft:stone"}],
  "steps": [{"ticks": 40, "keys": "W"}, {"ticks": 15, "keys": ""}]
}
```

- `blocks[].state` is a full block-state string: `minecraft:stone`,
  `minecraft:water[level=0]`, `minecraft:oak_stairs[facing=east,half=bottom]`.
  Properties are applied by name through the block registry's `StateDefinition`.
- Item stacks use named ids: `"item": "minecraft:stone"`, enchantments are
  `"ench": [{"id": "minecraft:riptide", "level": 1}]` applied through
  `ItemStack.enchant`.
- Status effects use named ids: `"effect": "minecraft:speed"`.
- `attributes` (scenario level) adds transient modifiers to the player before the run, so the
  recorded start state carries them: `[{"name": "block_break_speed", "uuid": "a1", "amount": 1.0,
  "operation": "add_value"}]`. Names: `block_break_speed`, `mining_efficiency`,
  `submerged_mining_speed` and the ones an `events[].attribute` takes. Operations: `add_value`,
  `add_multiplied_base`, `add_multiplied_total`.
- `events[].server_block` may carry `"silent": true`: the integrated server changes the block
  without telling the client, so the client keeps showing the old state until its own prediction
  is corrected (a refused break or placement; record it with `received_wire`).
- `steps[].keys` are the same `WASDJNRLCUVM` letters as oracle-189
  (W forward, S back, A left, D right, J jump, N sneak, R sprint, L attack-held,
  C attack-click, U use-held, V use-click, M pick-block). A step may instead
  carry `"input": <0..127>` — the protocol-774 `ServerboundPlayerInputPacket`
  bitmask (bit0 forward, bit1 back, bit2 left, bit3 right, bit4 jump, bit5
  sneak, bit6 sprint) — which overrides the movement letters.
- Flags: `creative`, `adventure`, `spectator`, `fall` (record fall distance
  and health, reset it on setup), `wire` (add `wire` hex to packet entries),
  `loose` (skip setup block verification), `projectiles` (each tick, every arrow and trident in the
  client world as `projectiles[]`: id, type, position, motion and synced data like the vehicle state), `elytra`, `riptide`, `swim`
  (movement-mode markers understood by the replay side), `held_state`,
  `probe` ([x, y, z] positions whose block states are recorded per tick),
  `hand` (per tick `hand`: both first-person hand heights and their previous
  values, the drawn items, the held items with a component fingerprint
  without durability, and the lagging view angles).
- `frame_times` (per tick `frame`, the number of the drawn frame it ran in, `millis` since the
  run began, and `partial_tick`); with the event field `stall_ms`, which holds the client thread
  that long, it records how the client catches up after a slow frame
  (`1.21.11-stall`).
- `events[]`: `tick`, `held_slot`, `effect`, `remove_effect`, `abilities`
  (allow/flying/fly_speed/walk_speed/invulnerable), `attribute`
  (name/uuid/amount/operation/remove), `gamemode`, `velocity` ([x, y, z]
  applied client-side), `mount` (spawn an oak boat and ride it),
  `server_mount` (same fields as `mount`: the server spawns the vehicle and
  seats the player, so Set Passengers and the teleport come from the server),
  `server_dismount` (`true`: the server takes the player off).
  `server_vehicle` (same fields as `mount`: the server spawns a vehicle and seats
  nobody; each tick the client's copy is recorded as `client_vehicle` with its
  fall distance and status), `server_ride` (`true`: the server seats the player on
  the vehicle from `server_vehicle`, so a ride starts after the vehicle has stood
  on the client for a while).
- `entities[]`: `type` `player` | `mob` | `object`, `name` (entity type id
  for mob/object), `x`, `y`, `z`. Spawned client-side so attack/use packets
  have a real target. `baby` and `scale` set the target's age and scale
  attribute where the entity supports them; `server_mob` accepts the same
  fields and applies them before the server adds the entity. `floating` sets
  no gravity; `saddled`, `harnessed` and `tamed` control mount equipment or
  state; `passenger` is an entity type seated on the target; `facing` controls
  a hanging entity direction id; and `item` fills an item frame.
- `mount`: `name` (entity type id), `x`, `y`, `z`, `yaw`, `saddled`, `tamed`.
- `ui` with `hold_keys` or `release_keys`: X key names (`Shift_L`) pressed on the display
  itself with `xdotool`. The game then sees the key as held, for example for a shift-click in the chat;
  `press` and `shift` only send one event.
- `all_packets`: list the class name of every serverbound packet the recorder
  does not classify (as `other`), not only in combat scenarios.
- `inventory` slots are 0..26, the three main inventory rows (the recorder
  writes them into `Inventory` slots 9..35, matching the player menu order);
  `hotbar` slots are 0..8, `armor` slots are 0..3 (feet, legs, chest, head).

## Trace format

Same as oracle-189. Each tick entry has `tick`, `x`, `y`, `z`, `motion_*`,
`yaw`, `pitch` as raw IEEE bits in hex, plus `on_ground`, `sprinting`,
`sneaking`, `collided_horizontally`, and `packets` (serverbound packets sent
that tick). 1.21.11 adds `pose` (enum name such as `STANDING`, `CROUCHING`,
`SWIMMING`, `FALL_FLYING`, `SPIN_ATTACK`), `eye_height`, `bb_width`,
`bb_height`, `input` (the bitmask the client last sent), and
`attack_progress` (raw bits of `getAttackStrengthScale(0.5f)`). When `fall`
is set, `fall_distance` is the raw f64 bits (it is a double now, not float).

Packet entries classify into `ground` / `position` / `look` /
`position_look` (the four `ServerboundMovePlayerPacket` variants), `input`
(with `bits`), `action` (sprint/sneak/elytra start-stop via
`ServerboundPlayerCommandPacket`), `dig` (`ServerboundPlayerActionPacket`
with `pos`, `face`, `sequence`), `swing`, `use_item`, `use`, `use_entity`,
`click_window`, `close_window`, `creative_action`, `client_status`,
`held_item`, `abilities`, `steer` (`ServerboundMoveVehiclePacket`, always
with `wire`), `paddle` (`ServerboundPaddleBoatPacket`, always with `wire`).
While the player rides, each tick also has `vehicle`: position, motion, yaw,
pitch and ground of the vehicle, plus id and type, and for living mounts
health, movement speed, jump strength and step height. A tick where the
player was on a vehicle the scenario spawned but no longer is has
`left_vehicle`. Entries
that carry `wire` contain the packet payload re-serialized through the
packet's `STREAM_CODEC`, excluding the varint packet id — same convention as
oracle-189's `write(PacketByteBuf)`.

The first entry (`tick: -1`) mirrors oracle-189: `bounds` (the player AABB),
`entity_id`, `effects`, `attributes`, `abilities`, and `last_sent` — the
values `LocalPlayer` compares against when deciding which move packet to
emit (`xLast`, `yLast`, `zLast`, `yRotLast`, `xRotLast`, `lastSprinting`,
`inSneakingPose`, `lastOnGround`, `lastHorizontalCollision`,
`ticksSinceLastPositionPacketSent`, `lastPlayerInput`).

## Entity state

A scenario with `"entity_state": true` records, per tick, `entity_state` for every
non-local entity within 48 blocks: each synched data entry as wire bytes (`meta`,
with a default flag), plus decoded flags, pose, health, equipment, swing
(`swing_time`, arm, progress) and hurt (`hurtTime`, `deathTime`). Entity packets
(add, set data, animate, damage event, equipment, entity event, remove) are
recorded as `recv_*`. The event `{"tick": N, "server_swing": {"tag": "x", "hand": "main"|"off"}}`
makes tagged mobs swing on the server. Scenarios: `crates/mako-difftest/scenarios/1.21.11-entity-state`
(traces) and `1.21.11-entity-state-shots` (frames).

## Mixin interception points

- `MinecraftMixin` → `net.minecraft.client.Minecraft.tick()` at HEAD and
  TAIL (input applied at HEAD, snapshot collected at TAIL).
- `ConnectionMixin` → `net.minecraft.network.Connection.send(Packet,
  ChannelFutureListener, boolean)` at HEAD — the single funnel every
  serverbound packet passes through, matching oracle-189's
  `ClientConnection.send` hook.
- `LocalPlayerAccessor` → `net.minecraft.client.player.LocalPlayer`
  last-sent fields listed above.
- `MultiPlayerGameModeAccessor` →
  `net.minecraft.client.multiplayer.MultiPlayerGameMode` dig-state fields
  (`isDestroying`, `destroyDelay`, `destroyProgress`, `destroyBlockPos`),
  reset between scenarios.
- `MinecraftAccessor` → `net.minecraft.client.Minecraft.rightClickDelay`,
  reset with the player's active item use between scenarios.

## Likely first-build fixes

Gradle cannot be run on this machine, so these Mojang mapping calls are the
most probable compile or runtime issues on the first real build:

- `WorldOpenFlows.createFreshLevel(String, LevelSettings, WorldOptions,
  Function<HolderLookup.Provider, WorldDimensions>, Screen)` — signature is
  confirmed against 1.21.11 mappings, but the trailing `Screen` argument is
  passed `mc.screen` and could need a different fallback screen.
- `WorldDimensions.withOverworld(Map, Holder<DimensionType>,
  ChunkGenerator)` — overload verified on 1.21.11; if it moved, build the
  stem map manually with `new LevelStem(holder, chunkGenerator)` and
  `Level.OVERWORLD`.
- `LocalPlayer` last-sent field names are the 1.21.11 official names
  (`xLast`, `yLast`, `zLast`, `yRotLast`, `xRotLast`, `lastOnGround`,
  `lastHorizontalCollision`, `inSneakingPose`, `lastSprinting`,
  `ticksSinceLastPositionPacketSent`, `lastPlayerInput`) — not the older
  `lastX`/`lastBaseY`/`lastYaw` yarn-style names.
- `ServerLevel.getEntities().getAll()` returns `Iterable<Entity>` in
  1.21.11 — used only for stray-entity cleanup during setup.
- `ServerPlayerGameMode.setGameModeForPlayer(GameType, GameType)` takes the
  new mode first and the previous mode second.
- `ServerGamePacketListenerImpl.teleport(double, double, double, float,
  float)` is the modern name for the old `requestTeleport`.
- `GameRules` keys are the 1.21.11 renamed constants `GameRules.SPAWN_MOBS`
  and `GameRules.ADVANCE_TIME` with `set(GameRule<T>, T, MinecraftServer)`.
- `Options` key fields are `keyUp`, `keyDown`, `keyLeft`, `keyRight`,
  `keyJump`, `keyShift`, `keySprint`, `keyAttack`, `keyUse`, `keyPickItem`;
  `KeyMapping.setDown(boolean)`/`KeyMapping.click(InputConstants.Key)`/
  `KeyMapping.releaseAll()` replace the 1.8.9 `KeyBinding` calls.
- Packet `wire` serialization reflects each packet's `STREAM_CODEC`
  static field into a `RegistryFriendlyByteBuf`; if a packet lacks that
  field the trace will throw — add a `write(FriendlyByteBuf)` fallback in
  `packetWire` if needed.
- `Identifier` is the renamed `ResourceLocation` in these mappings;
  `Identifier.parse` / `Identifier.fromNamespaceAndPath` are used.

## Screenshots

A scenario step with `"screenshot": "<name>"` saves the real client's frame on the last tick of that
step (854x480, GUI scale 2, FOV 70, clear noon, no view bobbing) as
`screenshots/<scenario>-<name>.png`, plus `<scenario>-<name>.state.json` (health, food, air, armour,
effects). `"tab": true` on a step holds the player list key. `events[].commands` run vanilla commands
on the integrated server as the console (write targets as `@p` or `@a`); `cleanup` commands run when
the scenario ends. Run the "Oracle traces" workflow with `screenshots` ticked; the frames are only in
the artifact. They contain Mojang textures and must never be committed (`.gitignore` and
`tools/check-no-oracle-shots.sh` in CI guard that).

Compare with our client (dev build, 1.21.11 game files, a display):

```sh
cargo build -p mako-client --features dev
MAKO_MINECRAFT_DIR=<dir with versions/1.21.11 and reports> python3 -I tools/oracle-compare.py \
  --run <workflow run id> --client target/debug/mako-client \
  --wrapper "gamescope --backend headless -W 854 -H 480 -w 854 -h 480 -r 30 --"
```

It prints a per-region difference table and writes side-by-side PNGs to the gitignored
`oracle-compare/`. Known gaps: our hosted world is not the oracle's stone platform (compare HUD
regions, not the world), our hosted server fills the hotbar with its own kit, and the 1.21.11 client
does not draw titles yet.

## Data packs in the world

A folder `datapack/<name>` next to the scenario files is copied into the world's `datapacks` folder after the world opens, found with `/reload` and turned on with `/datapack enable "file/<name>"` (the run waits about 10 s for both). Used by `1.21.11-shots-ui3` to give the real server its own advancement trees (the pack replaces the vanilla roots with display-less ones). The server lays the tree out itself and orders siblings by hash, so use chains.
