# Plan

An original harvest-build-conquer RTS for desktop (fullscreen), with a campaign, skirmish against the AI and,
later, lockstep multiplayer. It is a **modern 3D RTS**: real terrain height that matters in play, strong lighting
and effects, and modern controls. See [ARCHITECTURE.md](ARCHITECTURE.md) for how it's built and
GitHub issues for concrete work ([board](https://github.com/users/payano/projects/6);
[BACKLOG.md](BACKLOG.md) holds the items finished before the move).

## Principles
- **Playable early, fun first:** each milestone ends with something you can run and play.
- **Deterministic from day one:** multiplayer, replays and save games come almost for free later.
- **Data-driven:** balance, maps and missions are tweakable without code changes.
- **Modern look from lighting, not detail:** real-time sun and shadows, ambient occlusion, physically based
  materials, particles and post-processing carry the look. Models stay simple.
- **Placeholders first:** low-poly models and sounds generated in code. The real setting, names and content
  come later, and better models can be dropped in without changing anything else.

## Direction: modern 3D (decided 2026-12-06)
The first M1 work was a 2D pixel-art client on Macroquad. The owner wants the game to be properly 3D and modern,
so the direction changed:

| Area | Direction |
|---|---|
| Rendering | Full 3D: perspective camera, real terrain mesh, lighting, shadows, effects |
| Engine | **Bevy** replaces Macroquad in `game-client`. `game-core` is unchanged and stays engine-free |
| Height in gameplay | **Matters** (level B): high ground gives sight and range, ridges block line of sight, cliffs are crossed only at ramps, slopes slow vehicles, shells fly in arcs and can hit terrain, aircraft fly at altitude |
| Physics | No physics engine in the sim (it can't stay deterministic). Purely visual effects (debris, wreck tumbling) may use client-side physics |
| Art | **Stylized low-poly, made in code** for now: flat- or softly-shaded shapes, faction colours, strong lighting. Higher-poly models (glTF) will be loaded later, so model code sits behind one interface that a loaded model can replace: a model contract (named parts, team colour material, mount points for upgrade parts, animation clip names; BACKLOG X-13) that code-made and imported models both meet. Whether the final look stays code-made or moves to imported models is open (X-15) |
| Camera | Free RTS camera: pan, smooth zoom from overview down to near the ground, free rotation with a key to reset to north |
| Controls and interface | Modern RTS conventions: control groups, shift-queued orders, rally points, smart right-click, a minimal heads-up interface and a minimap instead of a heavy sidebar |

**Confirmed by the owner after the look prototype (M1-18, 2026-12-06):** the art style, height level B and free
camera rotation. The prototype is kept as a reference on the `look-prototype` branch and the
`m1-18-look-prototype` tag; it is not part of the workspace on `main`.

## Milestones

### M0: Foundations (docs) ✅
Plan, architecture, backlog, CLAUDE.md, git repo.

### M1: Skeleton: "a 3D world you can look at"
Cargo workspace, fixed-point maths, seeded RNG, map model with **elevation**, procedural generator with
plateaus, cliffs and ramps, fixed-tick simulation, determinism test. A **Bevy** client: fullscreen window,
3D terrain with lighting and shadows, RTS camera (pan, zoom, rotate), a few low-poly units you can select and
move, game speed control, debug overlay, headless screenshot mode.
Work order: look prototype (M1-18) → elevation in the core (M1-19) → Bevy client (M1-20 to M1-25) → the remaining
M1 items on the new client.
**Done when:** `cargo run --release` opens fullscreen on a lit 3D map, you can move units around, and tests pass.

### M2: Movement & economy: "the harvest loop"
A* pathfinding over the height map (slopes cost more, cliffs block except at ramps), unit collision and
separation, harvester → ore field → refinery → credits loop, construction yard, building placement on flat
buildable ground, power, a production queue, the heads-up interface, modern order controls.
**Done when:** you can build a base and grow your economy.

### M3: Combat & opponent: "a real skirmish"
Combat units, weapons, ballistic projectiles in 3D fixed point, health, death and lasting wrecks; targeting and
attack-move; turrets; high-ground bonuses; fog of war with line of sight over terrain; a simple AI opponent that
builds, harvests and attacks; win/lose.
**Done when:** you can play a full skirmish against the AI and win or lose.

### M4: Tools: "tweak it yourself"
Data files with hot reload; in-game map editor (terrain, heights, ramps, ore); procedural generator with live
sliders; debug and tweak panel; save/load of maps.
**Done when:** the owner can make a map and rebalance units without touching code.

### M5: Audio, effects & feel
Audio system (music manager with adaptive calm/battle tracks, sound effects, voice lines). Visual polish: GPU
particles (dust, smoke, fire, explosions, debris), decals (tracks, scorch marks), bloom and heat haze, buildings
that rise when built, units that lean and turn turrets. Placeholder sounds generated in code. Settings menu
(volume, resolution, graphics quality, keys).

### M6: Campaign & cutscenes
Mission format with triggers and objectives; a campaign map with territory choice; briefings
(illustrated + narration); save games; three factions with differences; a first set of missions per faction.
**Cutscenes in the game engine** (design in [ARCHITECTURE.md](ARCHITECTURE.md#cutscenes)): cinematics for the
intro and between missions, in-mission scenes fired by triggers, and short camera moments. Timelines in RON files
(camera paths, actors, effects, lighting, sound, subtitles with portraits, letterbox, fades), skippable and
replayable, with a timeline preview tool.
**Done when:** the campaign has an intro cinematic, at least one in-mission scene and one between-mission scene,
all skippable, and can be played from start to finish.

### M7: Multiplayer
`game-net`: lockstep with input delay, lobby/relay, desync detection, replays; 1v1 then up to 4 players;
co-op campaign stretch goal.

### M8: Identity & content
Choose the setting, game name, factions, units; final models (code-made, commissioned or licensed), music,
voices; polish the interface; balance; packaging for Linux, Windows, macOS.

## Open decisions
| Decision | When needed | Status |
|---|---|---|
| Setting, game name, factions | Before M6 (content) | Open; placeholders for now |
| Art style | Look prototype (M1-18) | **Decided:** stylized low-poly made in code as the proof of concept; load higher-poly models later |
| How much height matters in play | Look prototype (M1-18) | **Decided:** level B (see the table above) |
| Camera rotation | Look prototype (M1-18) | **Decided:** free rotation, with a key to reset to north |
| Bevy version | M1-20 | **Decided:** 0.20.1, pinned (`=0.20.1`); upgraded deliberately |
| Map size limits | M2 (pathfinding design) | Default 128×128, max ~256×256 |
| Data triggers vs. Rhai scripting | M6 | Start with data triggers |
| How characters appear in cutscenes | M6 (format), M8 (art) | Proposed: portraits in dialogue boxes; no animated human figures at first |
| Voice acting in cutscenes | M8 | Open: AI voices, voice actors, or text only |
| Network transport (QUIC vs. WebRTC) | M7 | Open |
| Web build as a target | Any time | Not a goal; Bevy's WebGPU build keeps it possible |
| Minimum GPU | M1-23 | Vulkan/Metal/DX12 class; a low-quality setting for weaker GPUs |

## Risks
| Risk | Mitigation |
|---|---|
| A desync bug creeps in late | Determinism rules + per-tick checksum test from M1; run AI-vs-AI soak tests |
| Height in gameplay complicates the sim (slopes, line of sight, ballistics) | Integer height layer on the tile grid; fixed-point 3D only where needed; a test for every rule |
| Bevy changes its API every release | Pin the version; keep engine code thin and in `game-client`; upgrade as a dedicated backlog item |
| Long Bevy compile times | Dynamic linking in dev builds, a fast linker (mold), optimised dependencies |
| Screenshots need a GPU (headless runs) | Render offscreen to an image; fall back to a software Vulkan driver (lavapipe) when no GPU is present |
| Code-made models look cheap | The look comes from lighting, materials and effects; the look prototype checks this before committing |
| Pathfinding performance with many units | Time-sliced A*, flow fields, hierarchical A* if needed |
| Cutscenes are slow to make and hard for Claude to judge | Text timeline files, a preview tool, frame captures and recorded video for review; the owner signs off on each scene |
| Scope creep | Each milestone must be playable; backlog is prioritised |
| Content (art/music) quality | Keep placeholders swappable; decide on content sources in M8 |
