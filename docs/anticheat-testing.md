# Anticheat testing

Goal: zero Grim flags in every scenario before anyone plays on a real network.

## Setup

The setup already exists. Full description: `docs/04-compatibility-and-performance.md`, section "Anticheat test server".

- `tools/grim-server.ps1` / `.sh`: downloads Paper 1.8.8 (PaperMC API, SHA-256 checked) and GrimAC (Modrinth, SHA-512 checked) into `.local/grim-server/` (git-ignored). Offline mode, port 25571, flat world, Grim logs every flag and never kicks.
- `tools/anticheat-test.ps1` / `.sh`: runs every `--bot` scenario and prints a table.
- `tools/grim-report.ps1` / `.sh`: counts flags per check in a log range.

Automated runs: the `Anticheat` workflow (`.github/workflows/anticheat.yml`) runs every scenario plus 10 extra `hit-stand` runs on the self-hosted runner `mako-runner` (LXC 110 on the Proxmox host, labels `mako` and `grim`). It runs on pull requests that touch the client, protocol, physics, world or inventory crates, nightly at 02:30 UTC, and by hand (Actions > Anticheat > Run workflow, with scenarios and the number of extra `hit-stand` runs). The result table goes to the job summary and as a comment on the PR; any flag fails the job. The runner has `MAKO_ACCEPT_EULA=1` in `/home/runner/actions-runner/.env`: the founder accepted the Minecraft EULA for this runner on 2026-11-18. The runner reads `.env` only when its service starts.

Why Paper 1.8.8: most big 1.8 PvP networks run a 1.8.8 server fork, and the 1.8.9 client joins it natively, with no ViaVersion between. A newer Paper with ViaVersion changes the packets the server sees. Use `-McVersion latest` for that second setup.

Java: Paper 1.8.8 runs on Java 25 (installed here) with `java.nio` and `java.lang` opened. No Java 8 needed.

EULA: the founder accepts the Minecraft EULA by running `grim-server` with `-AcceptEula` (or `MAKO_ACCEPT_EULA=1`). Agents must not accept it for the founder.

Run with an existing build, no cargo:

```
tools\grim-server.ps1 -Background -McVersion 1.8.8
$m = @(Get-Content .local\grim-server\logs\latest.log).Count
& "$env:LOCALAPPDATA\Mako Launcher Dev\mako-client.exe" --connect localhost:25571 --name Bot --headless --bot sprint-jump --seconds 20
tools\grim-report.ps1 -FromLine $m -Player Bot
tools\grim-server.ps1 -Stop
```

Do not start the Dev client with `--help`: it ignores the flag and opens a window.

## Scenarios

| Scenario | What the bot does | Needs |
| --- | --- | --- |
| idle | stands still | |
| walk | holds forward | |
| sprint | forward + sprint | |
| sprint-jump | forward + sprint + jump | |
| strafe-circle | sprints and turns 4.5 degrees per tick | |
| sneak-edge | sneaks forward | an edge (flat world has none) |
| stairs | sprints forward | stairs (flat world has none) |
| jump-spam | forward + jump | |
| swing | swings the arm every 10 ticks | a target for real combat checks |

## Results

Run on 2026-11-17: Paper 1.8.8 build 445, GrimAC 2.3.74, Dev client, 20 seconds per scenario, one player named Bot.

| Scenario | Flags | Grim check |
| --- | --- | --- |
| idle | 0 | none |
| walk | 0 | none |
| sprint | 0 | none |
| sprint-jump | 0 | none |
| strafe-circle | 0 | none |
| sneak-edge | 0 | none |
| stairs | 0 | none |
| jump-spam | 0 | none |
| swing | 0 | none |

"Clean" here means clean on a flat world. Stairs, slabs, edges, water, ladders and combat are not really exercised yet.

## Missing for full coverage

The bot only sends movement input and arm swings. These are missing, in order of value:

1. Terrain scenarios need a world with features: stairs, slabs, a ledge, water, a ladder, ice, soul sand, cobweb. Server side: a small prebuilt flat world, or a bot command that asks the server to build it. Client side: the bot needs to walk a route (a list of inputs per tick) instead of one fixed input.
2. Combat: a second bot or a server-spawned target, then the bot attacks it (use entity packet with the correct look direction). Grim checks Reach, hitbox, aim and combat packet order only with a real target.
3. Block place and break: dig, place and hotbar packets with a real held item. Needs creative or a given item.
4. Fall and damage: the bot must accept knockback and fall damage and keep moving. Needs a start height (server command or teleport).
5. Knockback: a target that hits the bot, so the client velocity handling is tested.
6. A route format for bot scenarios (file or CLI list) so new scenarios do not need a code change.

## Route scenarios (issue #214)

Run: `toolsnticheat-test.ps1` builds the world from `tools/anticheat/world.route`, then runs every scenario in `tools/anticheat/scenarios/`. `--bot-route <file>` runs one route. Route format: one line per segment, `<ticks> <tokens>`; tokens: forward back left right jump sneak sprint lhold rhold lclick[=N] rclick[=N] yaw=F pitch=F turn=F aim=player slot=N. `chat <text>` sends chat or a command. `repeat N` ... `end` loops. `# target: <name>` starts a second client (Target) from `tools/anticheat/targets/<name>.route`.

One full run on 2026-11-17 (Paper 1.8.8, GrimAC 2.3.74): 0 flags in all 23 route scenarios. An earlier hit-stand run had 2 Reach flags (3.0217 and 3.0052 blocks). It did not repeat after the bot picked targets before entity smoothing, like app.rs. Needs repeat runs.

Not done: repeat runs for Reach, GitHub issues, .sh scripts untested on Linux.

### Route scenario results (2026-11-18, merged main, Paper 1.8.8 + GrimAC 2.3.74)

| Scenario | What it does | Bot flags | Target flags |
| --- | --- | --- | --- |
| block-hit | wooden sword block-hit (attack + block in one tick) against Target | 0 | 0 |
| break-front | break a dirt wall (hold left click) | 0 | 0 |
| break-under | dig straight down | 0 | 0 |
| bridge-forward | sneak bridge backwards, pitch 80 | 0 | 0 |
| bridge-side | sneak bridge with back+left, yaw 45 | 0 | 0 |
| cobweb | sprint, walk and jump in cobweb | 0 | 0 |
| edge-sneak | sneak on every edge of a platform, walk off | 0 | 0 |
| fall-ground | 12 block fall onto ground | 0 | 0 |
| fall-pit | sprint into an 11 block pit | 0 | 0 |
| hit-sprint | sprint + W-tap hits | 0 | 0 |
| hit-stand | stand and hit at 6.7 cps | 0 | 0 |
| ice-sprint | sprint, jump, brake and strafe on ice | 0 | 0 |
| jump-crit | jump and hit on the way down | 0 | 0 |
| kb-idle | stand while Target hits (knockback received) | 0 | 0 |
| kb-jump | jump while Target hits | 0 | 0 |
| kb-sprint | sprint while Target hits | 0 | 0 |
| ladder | climb, hold and slide down a ladder | 0 | 0 |
| pillar | jump and place blocks under feet | 0 | 0 |
| slabs | slab steps and a full block jump | 0 | 0 |
| soul-sand | sprint, jump, walk and sneak | 0 | 0 |
| stairs | stairs up and down, both directions | 0 | 0 |
| strafe-hit | strafe left and right while hitting | 0 | 0 |
| swim | surface swim, dive, climb out | 0 | 0 |

Two full runs (before and after merging main) gave 0 flags in all 23 route scenarios and all 9 basic scenarios. The only flag seen was in the first hit-stand run: Reach 3.02170 and 3.00523 blocks (type=player). Tracked in a GitHub issue.


### Scenarios from the Grim 1.8.9 compatibility plan (2026-11-18)

Added from section 3 of `docs/plans/2026-11-18-grim-189-compatibility.md`. Not yet run on the runner; the first PR run posts the results. Two new Target routes: `strafe` (moves sideways, stands, is teleported by the server) and `web-attack` (hits the Bot from the east).

| Scenario (plan rank) | What it does | Target checks |
| --- | --- | --- |
| idle-turn (1) | stands 45 ticks, then small turns of 1 and 2 mouse counts on tick 20 and in alternating ticks | BadPacketsE/V, AimDuplicateLook |
| sprint-hit-miss (2) | sprint 6 ticks, click, forward 4 ticks: aimed hit, facing away (miss), standing hit | PacketOrderB, Simulation, sprint checks |
| moving-target (3) | looks away, turns onto a strafing, still and server-teleported Target in one tick, clicks the next | Reach, Hitboxes |
| correction-walk (4) | walks and turns, `/tp` with relative or absolute position and angles, keeps walking and selects a slot | BadPacketsN, Post, Simulation |
| sword-block (7) | slot change, sword use, attack while using, release, attack again; against air and against a player | PacketOrderE/I/M, MultiActionsA/E, NoSlow |
| dig-cancel (9) | digs a dirt row, turns to the next row, releases, switches to a shovel, digs until it breaks | WrongBreak, PositionBreakB, FastBreak, NoSwingBreak |
| stair-sneak (10) | walks up stairs onto the plateau, sneaks to its edges sideways and diagonally, walks off; mirrored from the other end | Simulation, GroundSpoof, Phase |
| kb-web (11) | walks into the cobweb lane while the Target hits it, so knockback arrives while entering the web | AntiKB, Simulation |
| land-jump (12) | falls 4 blocks with jump held (jump on the first grounded tick), with different delays and while turning | NoFall, GroundSpoof, Simulation |

Not expressible with the current route language: rank 5 (needs a command to stall a frame or the network for N ms), rank 6 (needs window click and close commands plus a barrier on the game thread), rank 8 (needs a place command with a chosen face and cursor, and server-side rejection of a placement), rank 13 (needs raw mouse counts, a sensitivity setting and two frames per tick), rank 14 (needs a server running ViaVersion; the world part is only `/setblock`). Parts of ranks 1 and 3 that need sub-0.03 pushes or a rejected move are also missing.

## kb-web: second velocity while floating in a cobweb (2026-11-20)

Seven oracle scenarios (`kb_web_twice_*`) were recorded with the real 1.8.9 client on the Proxmox runner (Oracle traces workflow, run 44706209728). They cover the case behind the Grim flags: after a first knockback the player floats inside the web, falls about 0.004 blocks per tick, so the vanilla client sends only on-ground packets without a position, and then a second Entity Velocity arrives (2, 4 or 6 ticks later, with or without W held, and once pushing deeper into the web). The movement difftest replays them in `mako-physics` tick for tick, including every packet. If they match, Mako sends Grim the same packets as vanilla in this case, and the kb-web flags are a Grim false positive (see GrimAnticheat/Grim#522).

### kb-web and Grim (issue #242, 2026-11-19)

Run against a newer Grim with `tools/anticheat-test.sh --grim-channel alpha` (or the `grim_channel` input of the Anticheat workflow). Flagged scenarios now print Grim's flag lines and the Bot's `knockback at route tick` trace (position, motion, ground, web flag and the movement packet for 6 ticks after each Entity Velocity).

Results for kb-web only: GrimAC 2.3.74 (run 44617222914) Simulation=8 AntiKB=3; GrimAC 2.3.75-47e82df alpha (run 44617217544) Simulation=3 AntiKB=1. Offsets are 0.0063 to 0.0251.

Every flag burst follows the same case: the Bot floats inside the web (knocked up into it, or hit again while floating), moves less than 0.03 per tick, so it sends only on-ground packets for 4 or 5 ticks, and a new Entity Velocity arrives in that state. Hits that land while the Bot stands in the web, or outside it, do not flag.

Mako matches vanilla here: velocity replaces motion before the tick, the web flag from the last move scales that motion (x/z by 0.25, y by 0.05) and zeroes it, and the 0.03 position rule is the same. The 18 `kb_web_*` oracle traces (#249) confirm this tick by tick. The alpha flags less, so this is Grim's 0.03 handling in cobwebs (see GrimAnticheat/Grim#522, still open). No physics change. The second-velocity case is covered by the `kb_web_twice_*` traces above.

### Known false positive allowance (2026-11-20)

`tools/anticheat-test.sh` prints `kb-web` as `KNOWN (Grim #522)` instead of `FLAGGED` only while all of these hold: no Target flags, only Simulation (at most 12) and AntiKB (at most 6) flags on the Bot, and every Simulation and AntiKB offset is 0.03 or less (read from the `simulation offset` and `antikb offset` lines of `tools/grim-report.sh`). Any other flag type, a higher count, a bigger offset, or a flag in another scenario fails the job as before. The job log still prints the flag lines for a KNOWN row. Remove `known_false_positive` from the script when Grim fixes #522. Decision: `docs/decisions.md`, 2026-11-20.

## PvP, item and movement scenarios (PR #451, 2026-11-23)

36 more route scenarios for real 1.8.9 PvP and normal play (part of #447). New Target routes: `follow-edge`, `follow-pool`, `follow-slab`, `follow-stairs` (walk at the Bot on that part of the world), `attack-corner`, `attack-ladder` (hit the Bot there) and `attack-east` (a second attacker, `Target2`). A route can start a second Target with a `# target2: <name>` header; its flags count as Target flags.

| Scenario | What the Bot does | Target |
| --- | --- | --- |
| blockhit-cps10 | block-hit spam at about 10 cps, uneven gaps, wooden sword | follow |
| blockhit-cps14 | block-hit spam at about 14 cps | follow |
| bow-shoot | full and short bow draws, also while walking | follow |
| break-tool-vs-hand | breaks stone and dirt by hand and with the right tool, switches tool mid-dig | |
| combo-corner | comboed into a corner with walls on three sides, holds forward, jumps and hits back | attack-corner |
| crit-chain | 15 jump crits in a row with forward held | follow |
| death-respawn | dies, respawns and sprints, jumps and strafes at once, three times | |
| drink-potion-moving | drinks swiftness potions standing, walking, holding sprint and jump | |
| eat-gapple-moving | eats golden apples standing, walking, strafing, holding sprint and jump | |
| ender-pearl | throws pearls, is teleported on landing, walks on | |
| fight-edge | fight on the edge platform: knocked over the edge, sneaks back | follow-edge |
| fight-long | one minute of sprint hits, strafes, jump hits and back steps | follow |
| fight-pool | fight while swimming | follow-pool |
| fight-slabs | fight on the slab lane | follow-slab |
| fight-stairs | fight on the walled stairs lane (z=160) | follow-stairs |
| fishing-cast | casts and reels in a rod standing, walking and sprinting | |
| fishing-pull | pulls the Target with the rod between sword hits | follow |
| hotbar-fast-fight | changes hotbar slot every tick or two while fighting | follow |
| ice-soul-sprint | sprint-jumps from ice onto soul sand and back | |
| jump-boost | Jump Boost II and IV jumps and landings | |
| ladder-hit | climbs a ladder while the Target hits from below | attack-ladder |
| lava-bucket | places and picks up lava and water in front, standing and walking | |
| long-sprint-chunks | long sprint and sprint-jumps across many chunk borders | |
| place-slab-side | places slabs against a slab side, the server removes them, places again | |
| place-sprint-jump | places blocks while sprint-jumping (bridging) | |
| slowness | Slowness II movement, the effect ends while moving | |
| sneak-slab-edge | sneaks off the edge onto a half block lower slab | |
| speed2-sprint-jump | Speed II movement, the effect ends while moving | |
| splash-heal | instant damage, then a splash healing potion at the own feet | |
| sprint-reset-sneak | hits, sneaks 2 ticks to drop sprint, sprints again | follow |
| stap-jump-reset | jump reset and S-tap while the Target sprint-hits it | attack |
| strafe-circle-fight | circles the Target with sprint, jumps and hits | follow |
| tp-then-move | server teleports (far, high, close, new angles) followed by movement | |
| two-attackers | two players hit it from both sides, it hits back and moves | attack + attack-east |
| water-bucket-mlg | water bucket MLG from about 20 blocks | |
| wtap-combo | 14 W-tap hits in a row | follow |

Not expressible yet: inventory clicks while walking (needs window click and close commands, see rank 6 above).

### First run (run 45160919746, Paper 1.8.8 + GrimAC 2.3.74)

28 of 35 scenarios clean (two-attackers did not exist yet). Every flag was Simulation, on the Bot, none on a Target.

| Scenario | Bot flags | Cause |
| --- | --- | --- |
| fight-long | 93 | our bug: server sprint reset (below) |
| fight-slabs | 30 | our bug: server sprint reset |
| fight-edge | 22 | our bug: server sprint reset |
| fight-stairs | 8 | our bug: server sprint reset |
| strafe-circle-fight | 4 | our bug: server sprint reset |
| lava-bucket | 3 | open, offsets 0.0019 to 0.0012 |
| tp-then-move | 1 | open, offset 0.0059 |
| all other 28 | 0 | |

Server sprint reset: every fight burst started with an offset of 0.0294 (0.03 for diagonal input), the difference between walk and sprint acceleration times 0.98, then decayed with ground friction. It came once per sprint segment with more than one hit. After the first sprint hit the server clears its sprint flag and sends the own entity metadata (sprint bit off) and a movement speed snapshot without the sprint modifier. Vanilla 1.8.9 sets its sprint flag from the metadata; with the sprint key held it sprints again in the next tick and adds the modifier back. Mako ignored the flag, applied the snapshot, stayed "sprinting" without the modifier and walked for a tick or two. Fixed on `main`: the client and the headless bot apply the flag in packet order (`PlayerUpdate::SprintFlag`), and the movement difftest replays recorded metadata. The traces `sprint_server_*` and `sprint_hit_*` in `crates/mako-difftest/traces/1.8.9` cover it.

### Run with the sprint reset fix (run 45206629480, 2026-11-23)

All 9 basic and 67 route scenarios plus 10 extra `hit-stand` runs (two-attackers was added after this run). 73 of 76 scenarios clean, `kb-web` KNOWN (Grim #522, Simulation 5, AntiKB 1).

| Scenario | Bot flags | First run | Status |
| --- | --- | --- | --- |
| fight-long | 0 | 93 | fixed |
| fight-slabs | 0 | 30 | fixed |
| fight-stairs | 0 | 8 | fixed |
| strafe-circle-fight | 0 | 4 | fixed |
| lava-bucket | 0 | 3 | clean this run; the first-run flags decayed by 0.8 per tick (water drag), not repeated yet |
| fight-edge | 15 (max 0.0143) | 22 | open, #475: starts at 0.0088 = 0.0294 x 0.3, a sneaking tick with a different speed modifier |
| tp-then-move | 1 (0.00588) | 1 | open, #476: 0.00588 = 0.006 x 0.98, sprint vs walk air speed in one tick |
| stap-jump-reset | 1 (0.00588) | 0 | open, #476: same signature |

### Second run with the fix (run 45218728672, 2026-11-23)

All 9 basic and 68 route scenarios (with two-attackers) plus 10 extra `hit-stand` runs. Only `tp-then-move` flagged: Simulation 1, offset 0.00588 (#476, third run in a row). `kb-web` KNOWN (Simulation 1, AntiKB 1). `fight-edge` and `stap-jump-reset` were clean, so #475 and the `stap-jump-reset` part of #476 do not repeat every run. `two-attackers`: 40 Bot hits, 0 flags on the Bot and both Targets. In `combo-corner` the Bot landed no hits in both runs (the Target keeps it out of reach); the scenario still covers being comboed into the walls.

### Death screen fix (#476, #475, 2026-11-24)

Custom runs (a non-empty `scenarios` input) now set `MAKO_TICK_TRACE`: the headless client logs every tick (input, sprint, sneak, ground, movement speed attribute, air speed, position, motion, sent actions and packet) and every own-player packet it applies, and the script prints this trace plus the Grim flag lines for each flagged scenario.

The trace of run 45397666288 showed the cause of the `tp-then-move` flag: the 19-block fall after `/tp ... 150 ...` killed the Bot. The bot sent the respawn request in the same poll as the death, still holding W and sprint, so the new player started to sprint in its first tick after the respawn and never sent Stop Sprinting while dead. Mako used the walking air speed (0.02) in that first tick, as a fresh vanilla player does; Grim still had the sprint state from before the death and expected 0.026, hence 0.00588 = 0.006 x 0.98. A vanilla player cannot do this: the death screen releases all keys, so the dead player stops sprinting, and the Respawn button is enabled only after 20 ticks. The bot now ticks the dead player with no input for 20 ticks before it asks to respawn. No physics change. Run 45542735044 flagged it once more: after the respawn the bot pressed W and sprint in its very first tick. The real client moves exactly the same way when the keys are held through a respawn (trace `respawn_sprint_hold`), but the death screen releases them, so a player has to press them again. The bot now keeps all keys released for 4 more ticks after a death.

Run 45404161773 (tp-then-move x2, fight-edge x5, stap-jump-reset x3, death-respawn): all clean. `fight-edge` (#475) has not flagged since run 45206629480 (9 runs since, 6 of them traced); the `stap-jump-reset` flag had the same 0.00588 signature as the death case.

### fight-stairs Target flags (2026-11-26)

From 2026-11-25 `fight-stairs` flagged now and then: 3 of about 22 full runs (runs 45553460982, 45648468732, 45758049548) and 3 of 10 in the traced run 45569380542. Every flag was Simulation on the Target only, offsets 0.007 to 0.026, never on the Bot. In each trace both players had fallen off the one block wide, open sided stairs lane and stood on the ground (y=131) at z=1.3, pressed against the south face of the plateau and overlapping, the Target looking almost straight up. The flag came on the tick of the Bot's knockback. Mako's knockback tick and the tick after it match the 1.8.9 movement formulas for the yaw it sent. A real vanilla 1.8.9 client in the Target role (`test/java-vs-grim`, run 45584697455) flagged 1 of 10 runs the same way (Simulation 3, offsets up to 0.023), so this is Grim in that spot, not Mako.

`fight-stairs` now runs on its own copy of the stairs lane at z=160 with glass walls at z=159 and z=161 (y=131 to 137), so neither player can fall off the sides. The open lane at z=0 stays as it was for `stairs` and `stair-sneak`, which need its exposed edges.

### Bucket scenarios (#44, 2026-12-07)

`lava-bucket` flagged RotationPlace 1 or Simulation (offsets 0.001 to 0.008) in about one of four full runs, `water-bucket-mlg` Simulation now and then. The traced runs 47854481620 (both scenarios x10) and 47855336667 (full suite) flagged RotationPlace at the same tick with the same positions. After the water pickup the bot stood in draining water, which pushed it from z -90.977152 to -91.003188 in route tick 177. That is under the 0.03 threshold, so the tick sent only a ground packet, as vanilla does. The click in the next tick aimed from z -91.003 at block (209, 130, -92). RotationPlace rays from the last sent position (z -90.977) and widens only its "eye inside the block" test by 0.03, so its ray stayed in row -91 and missed. A vanilla client sends the same packets here, so this is Grim, not Mako. Every Simulation flag of both scenarios also came while the bot stood in draining water.

The routes now pick the water up 3 ticks after placing it, before it flows (5 ticks), so no draining water is left. `water-bucket-mlg` also clicked 6 blocks above the ground, out of reach, so the water was placed only after landing and drained around the bot (and the fall killed it now and then). It now clicks with the eye 2.9 or 4.3 blocks above the ground (the teleport comes 1 or 2 ticks after the chat line) and has Resistance V.

### Intermittent flags in fight and knockback scenarios (2026-12-21)

20 of 710 shard jobs between 2026-12-19 and 2026-12-21 flagged (most often ladder-hit, two-attackers, fight-long, fight-edge, fight-pool), and a rerun of the same commit could be clean. Offsets repeat across runs: 0.029400, 0.045452, 0.054217.

What the numbers are (job 156232521472, two-attackers, and the flagged runs 50541971668 and 50606363669):

- 0.029400 = (0.13 - 0.10) * 0.98: one tick of sprint speed against walk speed with a 0.98 input, on the ground. Sneak input gives the same number (0.1 * 0.3 * 0.98), so the offset alone does not tell sprint from sneak. The Bot was not sneaking in those ticks.
- 0.045452 = 0.0294 * (1 + 0.546) and 0.054217 = 0.0294 * (1 + 0.546 + 0.546^2): the same 0.0294 added again each tick and decayed by ground friction 0.6 * 0.91 = 0.546. The sequence 0.0294, 0.016052, 0.014608 is 0.0294 * 0.546, then * 0.91 (the tick started on the ground, the next ones in the air). In run 50606363669 it is 0.0294, 0.009625 = 0.016052 * 0.6, 0.005255, 0.002869: the 0.6 is an attack in that tick. So it is one motion error that Grim carries forward, not noise.
- In job 156232521472 the flagged window holds one velocity tick that starts on the ground, with an attack and the sprint key held (route tick 85). Mako moved x by -0.092525: -0.355625 * 0.6 + 0.13 * 0.98 * sin(...) matches to 1e-5, which is the vanilla order (velocity, then the 0.6 attack slowdown, then input at sprint speed, because the held sprint key restarts the sprint in the same tick).
- The same state (velocity, attack, sprint start, ground) is clean in other runs (route tick 135 in the same job, tick 88 in run 50589161703), and a flagged and a clean two-attackers run send identical packets in the identical state. So the packets alone do not decide; the server side timing does.

Other flagged cases are not this one: fight-edge job 156155498647 (offsets 0.085722, 0.076204) has no knockback at all and follows a 180 degree yaw flip in one tick while sprinting, with two ticks that moved less than 0.03 and sent only a Look packet (as vanilla does). ladder-hit job 157090563794 got a setback in route tick 162 after a push along the south face of the edge platform (z = 22.3000000119, the bounding box edge touches the block face to within 4e-15).

Order checks in the client (reading code and traces): a Transaction is answered in `NetSession::handle` while the poll batch is read, in arrival order, and velocity is applied by the caller right after that poll and before the next tick, both in the headless bot (`headless.rs`) and in the game (`app.rs`). The Keep Alive reply is sent from the protocol thread, as vanilla does. No code path answers a transaction after the tick that used the velocity that followed it, unless the server's packets are split between two polls, which vanilla can also do. The test `velocity_between_two_transactions_keeps_arrival_and_reply_order` pins the order.

Not proven: which Grim rule produces the 0.0294. The existing logs have no Grim side data and no sub-second times, so the order of velocity, transactions, attack and movement inside one poll could not be shown. With `MAKO_TICK_TRACE` the client now logs `tick trace N recv order at T us: [...]` (transactions, velocity, teleport, sprint flag and speed attribute in arrival order, with microseconds since start), `tick trace N attack ...` (sprint and motion right after the attack slowdown) and `tick trace N sent at T us` before each tick line.

Lead from job 157110904279 (crit-chain, run 50892030822): the Target flagged Simulation once with offset 0.005079, with no knockback in the window. The Target walked forward while its yaw turned from -87 to -96 degrees, so its z motion was a few thousandths. In route ticks 124 to 126 the z motion after the tick was 0.004983, -0.004054 and -0.005173: the first two are under the 0.005 cut-off, so the client zeroes them at the start of the next tick before adding input, as vanilla does (the cut-off sits in `living_update` before the jump and the move, after the sprint checks and the attack slowdown). The offset is close to that limit, so Grim's cut-off handling is the lead, but the numbers do not match exactly (0.004983 against 0.005079) and it is not proven. The ladder-hit run 50891785060 also had velocities of 0.0025, 0.003375 and 0.005125 on x that the client zeroed or kept at the same limit.
