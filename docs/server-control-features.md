# Features servers can disable

Every built-in Mako mod, and every other Mako feature a server may want to turn off, is listed here. A server turns any of them off for its players through the plugin channel `mako:control` ([16-server-mod-control.md](16-server-mod-control.md)). The same list is on the website: `web/server-control.html`.

- **Default** is what a new player gets. Every mod is off until the player turns it on. Players who already chose keep their choice. The last two rows, `reconnect` and `cosmetics`, are not mods: they are on unless a server turns them off.
- A server can turn off one id, several ids, or every feature at once with `*` (this also covers features added in later client versions). Rules last for one connection.
- A feature a server turned off stays visible in the mod menu as "Disabled by server", with the server's reason. The player's own choice comes back on the next server.
- No mod changes the packets a vanilla 1.8.9 client sends. Per-mod packet notes are in [16-server-mod-control.md](16-server-mod-control.md#built-in-mod-ids).

The table is generated from the client's mod registry and checked by the `mako-mods` test `public_feature_list_matches_the_registry`. After adding or renaming a mod, run `MAKO_UPDATE_FEATURE_LIST=1 cargo test -p mako-mods features` to refresh it here and on the website.

<!-- server-features:start -->
| Id | Name | What it does | Default |
| --- | --- | --- | --- |
| `keystrokes` | Keystrokes | Shows your movement keys and mouse buttons. | Off |
| `cps` | CPS | Shows your clicks per second. | Off |
| `fps` | FPS | Shows your frames per second. | Off |
| `armor_status` | Armor status | Shows your armor and its durability. | Off |
| `potion_status` | Potion status | Shows active potion effects and their time left. | Off |
| `coordinates` | Coordinates | Shows your position and facing direction. | Off |
| `toggle_sprint` | Toggle sprint | Press sprint once to keep sprinting. | Off |
| `freelook` | Freelook | Look around without turning your player. | Off |
| `ping` | Ping | Shows your server-reported latency. | Off |
| `direction` | Direction | Shows your heading as a direction, compass point or degrees. | Off |
| `custom_crosshair` | Custom crosshair | Customize the aiming mark at the center of your screen. | Off |
| `zoom` | Zoom | Magnifies your view while you hold the zoom key. | Off |
| `fly_boost` | Creative fly boost | Flies faster in creative when you hold sprint. | Off |
| `item_counter` | Item counter | Counts one item across your inventory and hotbar. | Off |
| `playtime` | Playtime | Shows how long you have been in this session. | Off |
| `day_counter` | Day counter | Shows the in-game day, counted like the F3 screen. | Off |
| `stopwatch` | Stopwatch | A stopwatch on a key: press to start, again to stop, again to reset. | Off |
| `combo_counter` | Combo counter | Counts your hits on players in a row without taking damage. | Off |
| `health_indicator` | Health indicator | Shows the health of other players under their name tag and above mobs. | Off |
| `block_info` | Block info | Shows the name of the block you are looking at and the tool it needs. | Off |
| `cooldowns` | Cooldowns | Shows a timer after you throw an ender pearl or eat a golden apple. | Off |
| `clock` | Clock | Shows the local time. | Off |
| `pack_display` | Pack display | Lists your active resource packs and opens the pack organizer in game. | Off |
| `server_address` | Server address | Shows the address of the server you joined. | Off |
| `memory` | Memory | Shows how much memory the game process uses. | Off |
| `toggle_sneak` | Toggle sneak | Press sneak once to keep sneaking. | Off |
| `hurt_cam` | Hurt cam | Scales the camera tilt when you take damage. | Off |
| `block_outline` | Block outline | Changes the colour, thickness and fill of the block selection outline. | Off |
| `fov_changer` | FOV changer | Sets a custom field of view up to 150 and stops sprinting and speed effects from changing it. | Off |
| `hit_colour` | Hit colour | Changes the colour and strength of the red flash on hurt entities. | Off |
| `nick_hider` | Nick hider | Replaces your own name with a custom text on your screen. Servers never see it. | Off |
| `nametag` | Nametag | Changes how name tags are drawn: the dark box, a text shadow and the size. Drawing only. | Off |
| `glint_color` | Glint color | Changes the color and speed of the enchantment glint. | Off |
| `motion_blur` | Motion blur | Blends each frame of the world with the one before it. | Off |
| `shaders` | Shaders | Runs a shader pack over the drawn world. | Off |
| `particle_changer` | Particle changer | Shows more or bigger crit and sharpness particles when hits land. | Off |
| `menu_blur` | Menu blur | Blurs the game behind menus and inventories and sets its colour strength. | Off |
| `speedometer` | Speedometer | Shows how fast you move. | Off |
| `saturation` | Saturation | Shows the saturation the server sent with your food level. | Off |
| `compass` | Compass | A compass strip that turns with you. | Off |
| `inventory_hud` | Inventory HUD | Shows the items of your inventory on the screen. | Off |
| `paper_doll` | Paper doll | Shows your own player model on the screen. | Off |
| `low_fire` | Low fire | Lowers the flames on your screen while you burn. | Off |
| `view_model` | View model | Moves and resizes your hand and the item in it. Drawing only. | Off |
| `low_health` | Low health warning | Tints the edges of the screen red while your health is low. | Off |
| `scoreboard` | Scoreboard | Changes the scoreboard on the side of the screen. | Off |
| `chat` | Chat | Adds times, stacked repeats and a smooth chat. | Off |
| `tab_list` | Tab list | Changes the player list that the Tab key opens. | Off |
| `titles` | Titles | Changes the big titles and the text above the hotbar. | Off |
| `boss_bar` | Boss bar | Changes the boss bar at the top of the screen. | Off |
| `action_bar` | Action bar | Moves and resizes the text above the hotbar that servers send. Drawing only. | Off |
| `tnt_countdown` | TNT countdown | Shows the seconds left above lit TNT. | Off |
| `chunk_borders` | Chunk borders | Draws lines on the edges of the chunk you stand in, like F3+G. | Off |
| `hitbox` | Hitbox | Colors the F3+B hitboxes. The boxes keep the vanilla size and never show whether a target is in reach. | Off |
| `items_2d` | 2D items | Draws dropped items as flat pictures that face you, one per stack. Blocks stay 3D. Drawing only. | Off |
| `item_physics` | Item physics | Dropped items lie flat on the ground instead of floating and spinning. Drawing only: where items are and when you pick them up stays vanilla. | Off |
| `kill_sounds` | Kill sounds | Plays a sound of your choice on your screen when a player you just hit dies. Only you hear it. | Off |
| `scroll_tooltips` | Scrollable tooltips | Scroll item tooltips that are taller than the screen with the mouse wheel. | Off |
| `environment` | Environment | Sets your own time of day, weather, fog and clouds. Only you see it. | Off |
| `custom_sky` | Custom sky | Draws a new sky: a built-in one or the sky from your resource pack. Only you see it. | Off |
| `fullbright` | Fullbright | Lights up dark caves and nights so you can see everything. | Off |
| `waypoints` | Waypoints | Marks places you save yourself, with a name, a color, the distance and a beacon line. Saved per server and per world. | Off |
| `smooth_swap` | Smooth item swap | Your held item dips and rises smoothly when you switch items, instead of in straight steps. | Off |
| `old_animations` | 1.7 animations | Brings back the 1.7 look of blocking, the bow, held items, eating and the red armor flash. Drawing only. | Off |
| `reconnect` | Reconnect button | Shows a Reconnect button on the Connection Lost and Failed to connect screens. The player has no setting for it. | On |
| `cosmetics` | Mako cosmetics | Shows Mako capes on players, the Mako icon on name tags and in the tab list, and the player's own name tag in third person, and asks the Mako backend which players on the server use Mako and which capes they wear. The player's pick stays saved. | On |
<!-- server-features:end -->

## Example

```json
{"v":1,"type":"disable","mods":[{"id":"freelook","reason":"Freelook is not allowed in ranked games."},"zoom"]}
```
