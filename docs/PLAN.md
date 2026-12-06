# Plan

An original harvest-build-conquer RTS for desktop (fullscreen), with a campaign, skirmish against the AI and,
later, lockstep multiplayer. See [ARCHITECTURE.md](ARCHITECTURE.md) for how it's built and
[BACKLOG.md](BACKLOG.md) for concrete items.

## Principles
- **Playable early, fun first:** each milestone ends with something you can run and play.
- **Deterministic from day one:** multiplayer, replays and save games come almost for free later.
- **Data-driven:** balance, maps and missions are tweakable without code changes.
- **Placeholders first:** generated pixel art and sound; real setting, names and content come later.

## Milestones

### M0: Foundations (docs) ✅
Plan, architecture, backlog, CLAUDE.md, git repo.

### M1: Skeleton: "a world you can look at"
Cargo workspace, fullscreen window, procedurally generated tile map with placeholder art, camera
(pan, zoom, edge scroll), fixed-tick simulation, seeded RNG, fixed-point math, a few units you can select and
move in straight lines, game speed control, debug overlay, determinism test, screenshot mode.
**Done when:** `cargo run --release` opens fullscreen, you can move units around, and tests pass.

### M2: Movement & economy: "the harvest loop"
A* pathfinding, unit collision and separation, harvester → ore field → refinery → credits loop,
construction yard, building placement on buildable ground, power, a production queue, the sidebar interface.
**Done when:** you can build a base and grow your economy.

### M3: Combat & opponent: "a real skirmish"
Combat units, weapons, projectiles, health, death; targeting and attack-move; turrets; fog of war;
a simple AI opponent that builds, harvests and attacks; win/lose.
**Done when:** you can play a full skirmish against the AI and win or lose.

### M4: Tools: "tweak it yourself"
Data files with hot reload; in-game map editor; procedural generator with live sliders; debug and tweak panel;
save/load of maps.
**Done when:** the owner can make a map and rebalance units without touching code.

### M5: Audio & feel
Audio system (music manager with adaptive calm/battle tracks, sound effects, voice lines), visual effects
(explosions, smoke, tracks), placeholder sounds generated in code, settings menu (volume, resolution, keys).

### M6: Campaign
Mission format with triggers and objectives; a campaign map with territory choice; briefings
(illustrated + narration); in-engine cutscenes; save games; three factions with differences;
a first set of missions per faction.

### M7: Multiplayer
`game-net`: lockstep with input delay, lobby/relay, desync detection, replays; 1v1 then up to 4 players;
co-op campaign stretch goal.

### M8: Identity & content
Choose the setting, game name, factions, units; commission or generate final art, music, voices;
polish the interface; balance; packaging for Linux, Windows, macOS.

## Open decisions
| Decision | When needed | Status |
|---|---|---|
| Setting, game name, factions | Before M6 (content) | Open; placeholders for now |
| Art style (pixel scale, palette) | Before M8; placeholders before that | Open |
| Map size limits | M2 (pathfinding design) | Default 128×128, max ~256×256 |
| Data triggers vs. Rhai scripting | M6 | Start with data triggers |
| Network transport (QUIC vs. WebRTC) | M7 | Open |
| Web build as a target | Any time; Macroquad keeps it possible | Not a goal now |

## Risks
| Risk | Mitigation |
|---|---|
| A desync bug creeps in late | Determinism rules + per-tick checksum test from M1; run AI-vs-AI soak tests |
| The egui ↔ Macroquad bridge lags versions | Pin versions; fall back to egui-miniquad or custom panels |
| Pathfinding performance with many units | Time-sliced A*, flow fields, hierarchical A* if needed |
| Scope creep | Each milestone must be playable; backlog is prioritised |
| Content (art/music) quality | Keep placeholders swappable; decide on content sources in M8 |
