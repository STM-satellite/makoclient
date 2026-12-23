# Performance recording

Find out what makes the game slow while you play on a real server. Off by default. Costs nothing while off.

## Turn it on

- In the game: Options, Video Settings, `Record Performance: ON`. Turn it off the same way.
- Or start the client with the environment variable `MAKO_PERF_RECORD=1`.

Turn it on before you start the game if you want GPU times: the graphics device asks for GPU timestamps only when Record Performance (or `MAKO_PERF_RECORD`) is on at start. If you turn it on in the game, the CPU stages are still recorded and the start line says `"timing":"off until restart"`.

It records only while you are in a world and the game window has focus. Menus and a minimized window are skipped. Benchmark runs never record.

A 1.21.11 game started from the title screen is recorded too: frame times, spikes and GPU times. It has no CPU stage, packet or chunk counts yet, so its spikes show `unmeasured` or `between frames`.

## Where the file goes

- Windows: `%APPDATA%\mako-client\perf\<date>-<time>.jsonl`
- Linux: `~/.config/mako-client/perf/<date>-<time>.jsonl`

One file per run. The file stops growing at 64 MiB. The file stays on your computer and is never sent. See [data-we-send.md](data-we-send.md).

## What is in the file

One JSON object per line:

- `start`: client version, OS, the stage names, and `gpu`: adapter name, backend (`Dx12`, `Vulkan`, `Gl`, `Metal`), device type, driver, present mode and the GPU timing mode (`per section`, `per pass`, `unsupported` or `off until restart`). When GPU times are on it also lists the pass names in `gpu_passes`.
- `spike`: a frame slower than 2 times the median of the last frames. It has the frame time, the cause, the top 3 slow stages, all stage times in ms, what was going on (GUI open, entities, players, chunks loaded, chunks waiting for meshing, render distance, FPS limit, VSync, fullscreen kind) and the counters of the current second (chunk meshes built, packets received, draw calls). With GPU times on it also has `gpu_ms` (GPU time of the frame drawn in the slow frame) and `gpu_passes` (ms per pass). At most 10 spike lines per second are written. All spikes are still counted.
- `minute`: every 60 s. Median and worst frame time, mean time per stage, chunk meshes, packets in total and the top 8 packet types, most entities, most draw calls. With GPU times on: `gpu_frames` (timed frames), `gpu_ms` (mean GPU frame time) and `gpu_pass_mean` (mean ms per pass).
- `summary`: written when you close the game or turn recording off. Frames, average FPS, median, 1% low, 0.1% low, worst frame, number of spikes and spikes by cause.

The server address is not written. Packet types are counted by name only.

Stage names: `game tick` (without `network`), `network` (reading server packets), `build: hud`, `build: ui`, `build: mesh`, `acquire`, `uploads`, `build: draw`, `submit`, `present`, `gpu wait`, `title`, `between frames` (window events and the FPS limiter), `finish`. A spike whose biggest stage is under 30% of the frame is blamed on `unmeasured`.

## GPU passes

GPU times come from wgpu timestamp queries. The GPU writes a time stamp at the edges of each part of the frame. We read the stamps back a few frames later, so the game never waits for them. Pass names:

- `gpu culling`: Hi-Z build and the cull compute shaders (only when GPU culling is on).
- `sky`, `far terrain`, `terrain opaque`, `terrain cutout`, `translucent` (water, glass, ice).
- `entities` (and entity shadows and boxes), `block entities` (chests, signs, block cracks, block outline).
- `weather`, `clouds`, `particles` (and beacon beams).
- `hand` (first-person hand, water and screen overlays), `post and blur` (motion blur, menu blur, panorama), `hud and text`.
- `world pass`: only in `per pass` mode, where the adapter cannot stamp inside a pass. Then the world is one number.

Modes: `per section` needs `TIMESTAMP_QUERY_INSIDE_PASSES` and `TIMESTAMP_QUERY_INSIDE_ENCODERS` (DX12 and Vulkan on normal GPUs). `per pass` stamps only the start and end of each render pass. GL and adapters without timestamps get no GPU fields.

A pass time is the GPU time between two stamps. The GPU can overlap work, so the passes add up to about the GPU frame time, not exactly.

## Read it

```
python tools/perf-report.py <file.jsonl>
```

It prints the summary, the top causes of slow frames, the stages that cost the most in spikes, the GPU and a table of GPU time per pass (mean from the minute lines and average in spike frames). Give it the newest file in the folder when you pass a folder.

## Cost

When on: a few additions per frame into a fixed buffer, no allocation per frame, and one background thread that writes the file. GPU times add about 30 timestamps, one small resolve and one 256-byte copy per frame. Off: nothing, and the device does not ask for timestamp support.
