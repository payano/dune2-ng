# Architecture

## Goals that shape the design
| Goal | Consequence |
|---|---|
| Native desktop, fullscreen | Rust executable; Macroquad window with fullscreen toggle |
| Multiplayer later | **Deterministic lockstep simulation** from day one |
| Campaign mode | Missions, triggers and campaign state live in the simulation and data files |
| Tweakable maps and stats | Data-driven (RON files with hot reload), in-game editor, procedural generator with sliders |
| Engine can be swapped | All game logic is in `game-core`, which has **no engine dependency** |
| Built 100% by Claude | Everything is code or text; headless tests; screenshot-based visual checks |

## Layers

```
┌──────────────────────────────────────────────────────────────────────┐
│ game-client  (the executable; engine-specific, replaceable)          │
│                                                                      │
│  Input ──► Command builder     Renderer (interpolated)   Audio (kira)│
│  UI: sidebar, menus, briefings  Editor + debug panels (egui)         │
│  Campaign flow (menus, save/load), hot reload of assets              │
└───────────┬──────────────────────────────▲───────────────────────────┘
            │ Commands                     │ read-only state + events
            ▼                              │
┌──────────────────────────────────────────┴───────────────────────────┐
│ game-net  (later)  lockstep: exchange commands, schedule at tick+N,  │
│                    compare checksums, detect desync                  │
└───────────┬──────────────────────────────▲───────────────────────────┘
            ▼                              │
┌──────────────────────────────────────────┴───────────────────────────┐
│ game-core  (pure, deterministic, no I/O, no floats, no engine)       │
│                                                                      │
│  World::step(commands) ── fixed 20 ticks/s                           │
│  map · units · buildings · economy · combat · pathfinding · fog      │
│  AI players · mission triggers · campaign state · checksum           │
│  math: Fx / FxVec fixed point, seeded Rng                            │
└───────────▲──────────────────────────────────────────────────────────┘
            │ definitions (stats, maps, missions)
┌───────────┴──────────────────────────────────────────────────────────┐
│ game-data  serde types + loading/validation of RON/JSON files        │
└──────────────────────────────────────────────────────────────────────┘
```

**Dependency direction:** `game-client → game-net → game-core ← game-data`.
`game-core` depends on nothing project-external except tiny pure crates (if any).

## The core contract
```rust
// input
enum Command { Move { player, units, target }, Build { player, kind, tile }, Produce { .. }, Attack { .. }, ... }
// advance
world.step(&commands_for_this_tick);
// output
world.units(), world.buildings(), world.map(), world.players()  // read-only views
world.drain_events()   // "unit fired", "building finished", "mission won" → sounds, effects, UI
world.checksum()       // u64 over all state, for desync detection and tests
```
- The client turns mouse and keyboard input into `Command`s and never touches the world directly.
- AI players produce `Command`s through the same path as humans.
- Mission triggers run inside `step`, so they stay deterministic.

## Client modules (`crates/game-client/src`)
- `main.rs`: parses arguments once, builds the window config, hands control to `app`.
- `args.rs`: CLI (`--windowed`, `--screenshot <path> [--frames <n>]`, `--zoom <scale>`, `--center <x,y>`,
  `--help`); exit 64 on bad usage. `--zoom`/`--center` set the starting view, so screenshots can show any spot.
- `display.rs`: window config per mode; fullscreen toggle (F11 / Alt+Enter).
- `app.rs`: play loop and screenshot loop; builds the map, its `MapView` and the camera; `draw_frame()` is where
  rendering plugs in.
- `screenshot.rs`: framebuffer → upright opaque PNG, with real errors instead of panics.
- `camera.rs`: pure camera maths (no macroquad calls): zoom steps, world↔screen transforms, zoom toward a point,
  drag, scroll, clamping/centring, resize. Screen units are physical pixels; every zoom step is a whole number of
  pixels per tile and the map offset is rounded to whole pixels, so pixel art does not shimmer.
- `camera_control.rs`: thin input layer onto the camera: WASD/arrows and edge scroll (fullscreen, focused only)
  at a fixed screen speed, middle-drag, wheel zoom toward the cursor with platform-independent wheel stepping.
- `terrain_art.rs`: pure, deterministic placeholder pixel art (16 px per tile): per-terrain textures, organic
  borders, raised-terrain relief, ore crystals; bakes any tile rectangle plus half/quarter-size copies, in parallel.
- `noise.rs`: coordinate hash, value noise and Voronoi cells used by the art.
- `map_view.rs`: the map baked into 64×64-tile chunks (1024² textures, nearest filtering), re-bake of changed
  areas, drawing of visible chunks at the level that matches the zoom.
- `test_map.rs`: TEMPORARY hand-made 96×64 map until generated maps (M1-05) replace it at the call in `app::run`.

## Game loop (client)
```
every frame:
  read input → push Commands into the pending queue (stamped for a future tick)
  accumulator += frame_time × game_speed
  while accumulator ≥ 1/20 s:  world.step(pending for this tick)   (capped steps per frame)
  alpha = accumulator / tick_length
  render with positions interpolated prev → current by alpha   (smooth at any refresh rate)
```
- **Game speed** (pause, 0.5×–8×) only changes the number of ticks run per second.
- **Replays** = seed + map + list of (tick, command).
- **Save games** = a serialized `World` snapshot, plus the replay log for verification.

## Determinism rules
These are summarised in CLAUDE.md and enforced by tests:
- Fixed-point `Fx` (i32, 16.16) and `FxVec`; integer square root; trigonometry via lookup tables.
- One seeded PCG32 `Rng` inside the world.
- Entities in `Vec`s sorted by id; no hash-map iteration; no threads inside `step`.
- A test runs two worlds with the same seed and command script and asserts identical checksums every tick.
- Enforced by the compiler where possible: `game-core` is `#![no_std]` (only `core` + `alloc`, so no clocks,
  threads, I/O or hash maps exist), its `clippy.toml` disallows `f32`/`f64`, and `clippy::float_arithmetic` is denied.

## Multiplayer model (later)
- **Lockstep with input delay:** commands issued at tick T execute at T+N (N ≈ 3–6 ticks, 150–300 ms),
  which hides network latency.
- Each tick, peers exchange their command batches (empty batches too) and a checksum every K ticks.
- **Transport:** UDP (via `quinn`/QUIC or a lightweight reliable-UDP layer) for desktop; WebRTC (`matchbox`)
  if a web build happens. A small relay or lobby server for NAT traversal.
- **On desync:** log both states for diffing (debug builds dump the full world).

## Campaign and missions
- **Mission file** (RON): map reference, players and factions, starting units and buildings, credits, tech level,
  objectives, triggers.
- **Triggers:** data-driven `when <condition> do <actions>`. For example: tick ≥ X, area entered, building destroyed,
  credits ≥ X → spawn wave, show message, reveal area, win/lose, set flag.
  If data triggers become too limiting: embed **Rhai** with `no_float` (keeps scripts deterministic).
- **Campaign file:** territory map, mission graph (choices → next mission), carried-over state (tech level, score).
- **Briefings and cutscenes:** client-side (illustrated stills with pan and zoom, narration, text, in-engine
  camera scripts). Not part of the simulation unless they affect gameplay.

## Pathfinding
- A* on the tile grid using typed costs (sand, dunes slower, rock, impassable mountains and buildings).
- Group moves: formation offsets; later **flow fields** when many units share a destination.
- Time-sliced: a fixed node budget per tick keeps frame time stable and stays deterministic.
- Later if maps grow large: hierarchical A* over map chunks.
- Local avoidance: simple deterministic separation and yielding, no physics engine.

## Rendering
- Map baked into chunked textures (only touched chunks re-bake when terrain changes); units and buildings as
  sprites on top.
- Pixel art with nearest-neighbour filtering; zoom steps of 1/4, 1/2, 1, 2, 3, 4 and 6 screen pixels per art
  pixel. Below 1 a pre-shrunk (box-filtered) copy is drawn at 1:1, so zooming out never aliases.
- Fog of war: per-tile visibility grid from the sim, drawn as a texture overlay.
- Interpolated positions for smooth motion at any refresh rate.

## Software stack

| Area | Choice | Notes |
|---|---|---|
| Language | **Rust** (stable, 2024 edition) | Cargo workspace |
| Window, rendering, input | **Macroquad** 0.4 | Fullscreen, OpenGL; stable API; also builds to WebAssembly |
| Editor, debug and tweak panels | **egui** (via an egui-macroquad bridge) | Check bridge/version compatibility when adding |
| Game UI (sidebar, menus) | Custom-drawn in Macroquad | Pixel-art RTS interface |
| Audio | **kira** | Music crossfades, sound-effect mixing, positional panning |
| Data formats | **serde** + **RON** (JSON where tools need it) | Units, buildings, maps, missions, campaign |
| Hot reload | **notify** (file watcher) | Data and asset changes apply without restart |
| Mission scripting (if needed) | **Rhai** (`no_float`) | Deterministic embedded scripting |
| Networking (later) | **quinn** (QUIC/UDP) or **matchbox** (WebRTC) | Lockstep command exchange |
| Map editing | In-game editor (egui) + procedural generator | Tiled import optional |
| Tests | `cargo test`, determinism tests, headless sim runs | Screenshot mode in the client for visual checks |
| Lint and format | clippy (`-D warnings`), rustfmt | |
| Packaging | `cargo build --profile dist` per platform (fat LTO, stripped) | Linux first; Windows/macOS builds later (CI) |
| Content tools (outside code) | AI music/voice/image tools, asset packs, artists | All content original or properly licensed |

## Swapping the engine
Only `game-client` touches Macroquad, egui and kira. Moving to Bevy, Godot (godot-rust) or a web frontend
(core compiled to WebAssembly) means rewriting rendering, UI and audio glue. Simulation, AI, pathfinding,
missions, data formats and networking stay as they are.
