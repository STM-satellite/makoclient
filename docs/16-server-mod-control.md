# Server mod control (`mako:control`)

Version 1, 2026-11-12. Servers use this plugin message channel to turn off Mako mods for their players (CONTRIBUTING.md hard rule 5). Code: `crates/mako-mods/src/control.rs` (parser and rules), `crates/mako-mods/src/features.rs` (every id a server can turn off), `crates/mako-client/src/mods.rs` (client glue). The public list of those ids, with names, descriptions and defaults, is [server-control-features.md](server-control-features.md) and `web/server-control.html`.

## Rules

- The client sends nothing extra to a server that never mentions `mako:control`. A vanilla or plain Spigot server sees exactly the vanilla 1.8.9 packets (plus the `MC|Brand` value `mako` that the client already sent).
- A server opts in by listing `mako:control` in its own `REGISTER` plugin message (Bukkit and Spigot do this on join for every channel a plugin registers as incoming), or by sending any message on `mako:control`.
- Only then the client answers, once per connection, with:
  1. `REGISTER` with the payload `mako:control` (so `Player#sendPluginMessage` works on Bukkit), and
  2. a `hello` message on `mako:control` (below).
- Rules last for one connection. Disconnecting, a kick or joining another server clears them.
- Every built-in mod is off for a new player and every one can be turned off by a server. The `mako-mods` test `every_mod_is_off_by_default_and_has_a_server_control_id` walks the whole mod registry and fails if a mod is on by default or a server cannot disable it. Players who already turned mods on keep their saved choices.
- A mod a server turned off is never hidden. The mod menu shows it as "Disabled by server" with a lock and the server's reason. The player's own choice (enabled or disabled) is kept and comes back on the next server.

## Message format

Every message is one plugin message on the channel `mako:control`. The payload is UTF-8 JSON, with no length prefix, at most 32 KiB.

| Field | Type | Meaning |
| --- | --- | --- |
| `v` | integer | Protocol version. Must be `1`. Other values are ignored. |
| `type` | string | `disable`, `allow`, `reset` (server to client) or `hello` (client to server). |
| `mods` | array | Mod rules (see below). Required for `disable` and `allow`. At most 256 entries. |

A mod id is 1 to 64 characters from `a-z`, `0-9` and `_`, or `*` for every mod (including mods the client does not know yet). A message with any invalid part is ignored as a whole and logged.

### Server to client

Turn mods off, with an optional reason (at most 200 characters; colour codes and control characters are removed; the default is "Disabled by this server."):

```json
{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"Freelook is not allowed in ranked games."},"coordinates"]}
```

Turn every mod off, then allow some again:

```json
{"v":1,"type":"disable","mods":[{"id":"*","reason":"Tournament mode."}]}
{"v":1,"type":"allow","mods":["fps","cps"]}
```

`allow` removes ids from the disabled list. `allow` with `*` clears every rule, like `reset`:

```json
{"v":1,"type":"reset"}
```

### Client to server

Sent once, right after the client's `REGISTER`:

```json
{"v":1,"type":"hello","client":"mako","mods":["keystrokes","cps","fps","armor_status","potion_status","coordinates","toggle_sprint","freelook","ping","direction","custom_crosshair","zoom","fly_boost","...","old_animations","reconnect","cosmetics"]}
```

`mods` lists the ids the client knows, not which ones the player turned on: every built-in mod id in registry order, then `reconnect` and `cosmetics` (the example is shortened). The `mako-mods` test `hello_lists_every_feature` checks this.

## Built-in mod ids

| Id | Mod | Changes packets? |
| --- | --- | --- |
| `keystrokes` | Keystrokes | No |
| `cps` | CPS counter | No |
| `fps` | FPS counter | No |
| `ping` | Ping | No |
| `direction` | Direction | No |
| `armor_status` | Armor status | No |
| `potion_status` | Potion status | No |
| `coordinates` | Coordinates | No |
| `toggle_sprint` | Toggle sprint | No. It presses the same sprint input vanilla's sprint key does, so movement and packets are those of a player holding the key (checked against the real client, see below). |
| `toggle_sneak` | Toggle sneak | No. It holds the same sneak input vanilla's sneak key does, so movement and packets are those of a player holding shift (checked against the real client, see below). It is released when a screen opens, the window loses focus, a server turns it off, the player dies or leaves, and it is never latched while flying. |
| `freelook` | Freelook | No. It turns only the camera; the player's yaw and pitch, and so every rotation packet, stay as they were. Snap mode only changes which perspective is drawn. |
| `custom_crosshair` | Custom crosshair | No |
| `zoom` | Zoom | No. It changes the rendered field of view and can use the wheel for magnification while held. |
| `item_counter` | Item counter | No |
| `playtime` | Playtime | No |
| `combo_counter` | Combo counter | No. It reads the hurt status the server already sends for entities. |
| `health_indicator` | Health indicator | No. It reads the health the server already sends for players and mobs in entity metadata (index 6). It uses reported max health, player absorption and poison or wither when the server sends those values. Nothing is shown until the server sends health. |
| `fullbright` | Fullbright | No. It brightens the drawn light levels like the night vision effect. A server that wants dark caves can turn it off. |
| `cooldowns` | Cooldowns | No. It starts a local timer when you use an ender pearl or golden apple. It sends nothing and reads no server state. |
| `stopwatch` | Stopwatch | No. It is a local timer on a key. |
| `day_counter` | Day counter | No. It reads the world time the server already sends. |
| `block_info` | Block info | No. It reads the block under the crosshair from the client's own world copy. |
| `speedometer` | Speedometer | No. It shows the speed of the own player from the positions the client already has. |
| `saturation` | Saturation | No. It shows the saturation value the server sends with the food level. |
| `compass` | Compass | No. It shows the own heading as a strip. |
| `inventory_hud` | Inventory HUD | No. It shows the own inventory, which the client already has. |
| `paper_doll` | Paper doll | No. It draws the own player model on the HUD. |
| `low_fire` | Low fire | No. Drawing only: the flames on the screen while the own player burns sit lower or are more transparent. |
| `view_model` | View model | No. Drawing only: moves and resizes the hand and the held item. |
| `low_health` | Low health warning | No. It tints the screen edges from the own health the server sends. |
| `scoreboard` | Scoreboard | No. Drawing only: size, side, background and numbers of the sidebar. |
| `chat` | Chat | No. Drawing only: times, stacked repeats, smooth chat, background and history length. |
| `tab_list` | Tab list | No. Drawing only: the ping the server already sends as numbers, header, footer, size and background. |
| `titles` | Titles | No. Drawing only: size, opacity and place of titles, and hiding titles or the action bar. |
| `boss_bar` | Boss bar | No. Drawing only: size, place and hiding of the boss bar. |
| `action_bar` | Action bar | No. Drawing only: place, size, shadow and background of the text above the hotbar. The text, its timing and its fade stay vanilla. |
| `tnt_countdown` | TNT countdown | No. It counts down the vanilla 4-second fuse from when the client saw the lit TNT spawn. |
| `environment` | Environment | No. It changes only the drawn time of day, weather, fog and clouds. The world time and weather the server sends are kept. |
| `custom_sky` | Custom sky | No. It changes only the drawn sky: a built-in skybox or the OptiFine-format sky layers of the player's resource pack. It sends nothing and does not change time, physics or packets. Off by default. |
| `clock` | Clock | No |
| `server_address` | Server address | No |
| `memory` | Memory | No |
| `hurt_cam` | Hurt cam | No. It scales the camera roll the client already shows when the player is hurt. |
| `block_outline` | Block outline | No. It changes the colour, thickness and fill of the block selection outline. |
| `fov_changer` | FOV changer | No. It stops the sprint and speed or slowness effects from changing the field of view. Movement is unchanged. |
| `hit_colour` | Hit colour | No. It changes the colour and strength of the red flash on hurt entities. |
| `nick_hider` | Nick hider | No. It changes only the name and skin the client draws for the player. |
| `nametag` | Nametag | No. It changes only how the client draws name tags: the dark box, a text shadow and the size. Name tag text, range and who gets a tag stay vanilla, and nothing is sent. Off by default. |
| `glint_color` | Glint color | No. It only changes the color and scroll speed of the drawn enchantment glint and, with "Shiny potions", draws it on potions. |
| `motion_blur` | Motion blur | No. It blends the drawn frames. Off by default. |
| `shaders` | Shaders | No. It runs a shader pack over the drawn world, before the HUD. It sends nothing. Off by default. A pack can change what is visible (for example, see-through terrain); a server that wants vanilla visibility can turn it off. |
| `particle_changer` | Particle changer | No. It draws crit and sharpness particles 1 to 5 times and at another size. "Always show on your hits" draws your own crits once from the local hit, using the same vanilla conditions the client already checks (falling, not on the ground, ladder or water, no blindness, enchanted weapon), and skips the server's echo of that hit. It never shows a crit vanilla would not show. Off by default. |
| `environment` | Fog, time and weather | No. It changes only the drawn time of day (preset or a custom tick), weather (for example always clear), fog start and clouds. It sends nothing; the server's time and weather are untouched. Off by default. |
| `menu_blur` | Menu blur | No. It blurs the drawn game behind menus, inventories and screens and sets its saturation. Off by default. |
| `fly_boost` | Creative fly boost | No. It makes creative and spectator flight faster while sprinting. Works on servers unless the server disables it. |
| `tnt_countdown` | TNT countdown | No. It counts the vanilla 80-tick fuse down one step per game tick from the moment the primed TNT spawns (1.8.9 sends no fuse value) and draws the seconds above it. |
| `block_info` | Block info | No. It shows the name (from the loaded language file) of the block the crosshair already targets, the same block vanilla outlines, and the tool the public harvest rules ask for. It never looks through walls and shows no hidden data. |
| `chunk_borders` | Chunk borders | No. It draws lines on the edges of the chunk you stand in like F3+G, optionally corner lines of nearby chunks. |
| `items_2d` | 2D items | No. It draws dropped items as flat pictures facing the camera; blocks stay 3D. |
| `item_physics` | Item physics | No. It draws dropped items lying flat on the ground; positions and pickup stay vanilla. |
| `hitbox` | Hitbox | No. It only colors the F3+B hitboxes (players, mobs, other). The boxes keep the vanilla size and the color never depends on reach. |
| `kill_sounds` | Kill sounds | No. It plays a local sound when an entity you attacked in the last 3 seconds dies. It sends no packet and changes no timing. |
| `scroll_tooltips` | Scrollable tooltips | No. The mouse wheel moves an item tooltip that is taller than the screen. |
| `old_animations` | 1.7 animations | No. It changes how the hand, held items, eating and armor tint are drawn. The "swing while blocking" toggle starts only the local swing animation: it sends no swing or attack packet that vanilla would not send. |
| `old_animations` | 1.7 animations | No. It changes how the hand, the sword block pose, the bow pose, held items, eating and the red armor flash are drawn. The "swing while blocking" toggle starts only the local swing animation: it sends no swing or attack packet that vanilla would not send, and hit timing is unchanged. The "swing while using items" toggle (off by default) does the same for eating, drinking and the bow, plus local hit particles on the targeted block: no dig packet, no attack, no crack overlay. |
| `waypoints` | Waypoints | No. It draws markers the player saved by hand (name, color, distance, beacon line), stored per server and per world on the player's computer. It never creates waypoints from deaths or other players and reads no server state beyond the dimension. Turning it off hides the markers and closes the waypoint list. |
| `smooth_swap` | Smooth item swap | No. It only changes how the item in your own hand dips and rises in first person when you switch items (speed, depth and an eased curve). The selected slot, the item and when it can be used stay vanilla. Turning it off brings back the vanilla swap. |
| `pack_display` | Pack display | No. It lists the active resource packs in the HUD and opens the existing resource pack screen with a key. |

`cosmetics` is not a mod menu entry either. Disabling it hides Mako cosmetics (capes) and the Mako icon before names (name tags and tab list) on that connection: other players' and the local player's. It also hides the local player's own name tag in third person (setting "Show own nametag"). The client also stops asking the Mako backend which cosmetics the players on that server wear. The player's pick stays saved.

`reconnect` is not a mod menu entry. It switches the Reconnect button on the disconnect screens (Connection Lost and Failed to connect) off for the player. The client lists it in `hello` like the ids above. Only the server turns it off or on; the player has no setting for it.

## Example: Bukkit or Spigot plugin

A complete MIT-licensed example plugin for Spigot and Paper 1.8.8 lives in `tools/mako-control-plugin/`.

Build the plugin jar with Maven:

```sh
mvn -f tools/mako-control-plugin/pom.xml package
```

Drop `tools/mako-control-plugin/target/mako-control-plugin-1.0.0.jar` into your server's `plugins/` folder and start the server once to generate `plugins/MakoControl/config.yml`:

- **`config.yml`**: set `default-reason` and `disabled` (plain mod ids like `freelook`, objects with `id` and `reason`, or `*` to disable every mod). Use `allowed` to keep specific mods enabled when `*` is active.
- **Commands** (requires `makocontrol.admin`, default `op`):
  - `/makocontrol disable <id|*> [reason]` — disables a mod (or `*`) with an optional reason, updates `config.yml`, and pushes the rule to online Mako players.
  - `/makocontrol enable <id|*>` — re-allows a mod (or resets all rules when `*` is passed), updates `config.yml`, and notifies online Mako players.
  - `/makocontrol list` — prints active rules, allowed exceptions, and online Mako players with their reported mod count.
- **Join & reply handling**: the plugin registers `mako:control` as both an incoming and outgoing plugin channel, sends the configured disable rules once the client registers `mako:control` (`PlayerRegisterChannelEvent`), and logs each player's `hello` payload (client name and mod id list).

Minimal inline sketch of the Bukkit calls:

```java
getServer().getMessenger().registerIncomingPluginChannel(this, "mako:control", (channel, player, data) -> {});
getServer().getMessenger().registerOutgoingPluginChannel(this, "mako:control");
// later, after the client registered mako:control (PlayerRegisterChannelEvent):
byte[] rule = "{\"v\":1,\"type\":\"disable\",\"mods\":[{\"id\":\"freelook\",\"reason\":\"No freelook here.\"}]}"
        .getBytes(java.nio.charset.StandardCharsets.UTF_8);
player.sendPluginMessage(this, "mako:control", rule);
```

Registering the incoming channel makes Bukkit list `mako:control` in its `REGISTER` message, which lets the client answer. Send rules after the client's `REGISTER` arrived (`PlayerRegisterChannelEvent` for `mako:control`), or send the message through a packet library at any time.

## Tests

- `mako-mods` `features` tests: every registry mod is off by default and a `disable` message turns it off, the `hello` lists every id, this page's id table lists every built-in mod, and [server-control-features.md](server-control-features.md) and `web/server-control.html` match the registry (`MAKO_UPDATE_FEATURE_LIST=1 cargo test -p mako-mods features` refreshes them).
- `tools/mako-control-plugin` Maven tests (`mvn -f tools/mako-control-plugin/pom.xml test`): rule serialization/validation, `hello` parsing, `config.yml` round-trip, join/channel-register delivery, and `/makocontrol disable|enable|list`.
- Live run, 2026-11-26: Paper 1.8.8 (build 445, offline mode, `use-native-transport=false` on Java 21) with the example plugin, and a debug `mako-client` from `main` on Xvfb on the runner container. The plugin logged the client's `hello` (57 ids). Rules from `config.yml` (`freelook`, `zoom`) arrived on join, and `/makocontrol disable *`, `enable freelook` and `enable *` each changed the client's rules at once. Allowing a mod that was not disabled changed nothing. After a kick the saved mod choices were untouched.
- `mako-mods` unit tests: parsing every message type, rejected messages, reason cleaning, rule order, and that nothing is sent before the server speaks.
- `mako-client` `mods`, `mod_menu`, `net`, and `app` tests: every built-in mod plus `reconnect` and `cosmetics` can be disabled individually or with `*` and restored on disconnect; `ModMenu` keeps locked mods visible with `Locked` and the server's reason; real-TCP 1.8.9 handshake tests verify silent vanilla servers, `REGISTER`/`hello` reply, same-tick `nick_hider` un-masking, same-poll `disable` + `Disconnect`, and rule reset on leave.
- `mako-difftest`: `toggle_sprint_matches_vanilla_held_sprint_key` replays every recorded scenario that holds the sprint key through toggle sprint and compares movement and packets with the real 1.8.9 client; `toggle_sneak_matches_vanilla_held_sneak_key` does the same for the sneak key (23 scenarios); `freelook_never_changes_movement_or_packets` replays every scenario while freelook turns the camera. The toggle replays press on every change of the held key, as the sprint replay does, so they check that the latched input matches the held key; the press-once rule itself is covered by the `mako-mods` and `mako-client` unit tests.
