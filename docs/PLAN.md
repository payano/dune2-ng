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
| Base level rules | X-04 (#30) | **Decided** (#27): three levels, bought at the construction yard; a level unlocks units, buildings, building upgrades and research. A player who loses their last yard falls back to level 1 and keeps what is already built. The factory can make a new, expensive yard (#92). **Built** (#30): queued items that need a level the player lost are paid back; an upgrade needs buildings standing (refinery and factory in the shipped data) |
| Which research ships first | X-06 (#32) | **Proposed** (#28): six upgrades, three per base level; see Research below |

## Research: the first shortlist (#28)
Measured with AI against AI (`cargo run --release -p game-setup --example research_soak`): 200 generated
starts, each played twice with the sides swapped, one side with the upgrade. The score is that side's wins
(draws half), compared game by game with the same start without it, so the map's bias cancels; ±1.8 points is
one standard error. Research is paid as a debt taken from income before anything else. The full tables are
on #28.

What the soaks showed:
- **Plain "+20% health on everything" is the strongest research, not the weakest** (+7.5 points free, +4.6
  at 600 credits), and it is the one that **snowballs**: with one side 500 credits ahead, the leader gains
  +6.6 from it, the trailer only +2.7. It goes last (level 3) and costs the most.
- **A research for one unit type is diluted** while the army is a mix: the AI builds the four armed types
  evenly, so a tank-only upgrade touches a quarter of it. Heavy plating (tanks only, health +40%, speed
  −20%) still did as well as plating for everyone (+7.0), so tanks carry the fights. A player commits to a
  type by researching it; the AI must too (#82).
- **Price decides more than the effect**: most single-weapon upgrades are worth +3 to +5 free and nothing at
  500–600 credits paid early. The numbers below are cheaper where that showed.
- **No effect** (within ±2 free): turret range and armour (the AI has two turrets and fights in the field),
  longer howitzer range and guided shells (artillery is weak in the field, #25), sight +3 (the AI does not use
  sight), a bigger harvester load (worth +1.5 free, −3.2 at 600: early credits matter more than later ore),
  armour-piercing cannon shells. Reactive armour for raiders (heavy armour, −20% speed) made them worse
  (−4.1 paid): it gives up their one strength. These wait until the AI or the units give them a use.

The shortlist, in the form X-06's `upgrades.ron` is to take (percentages of the shipped value, or a value
replaced; `cost` in credits):
```ron
upgrades: [
    // Level 2
    (name: "heavy_plating",  level: 2, cost: 600, units: ["tank"],
     effects: [Health(140), Speed(80)]),                      // +7.0 free, +3.2 at 600
    (name: "rapid_rockets",  level: 2, cost: 400, weapons: ["rockets"],
     effects: [Reload(70)]),                                   // +5.1 free, +2.2 at 500
    (name: "long_barrel",    level: 2, cost: 400, weapons: ["cannon"],
     effects: [Range(120)]),                                   // +3.9 free, +0.9 at 600
    // Level 3
    (name: "autoloader",     level: 3, cost: 500, weapons: ["cannon"],
     effects: [Reload(80)]),                                   // +5.1 free, +0.0 at 600
    (name: "tandem_warheads", level: 3, cost: 400, weapons: ["rockets"],
     effects: [Versus("light", 70)]),                          // +3.4 free: lancers fight raiders too
    (name: "composite_plating", level: 3, cost: 900, units: ["tank", "raider", "lancer", "artillery"],
     effects: [Health(120)]),                                  // +7.5 free, +4.6 at 600; snowballs
]
```
Three per level, each bought once; none excludes another. Effects X-06 needs: health, speed and sight in
percent; range, reload and damage in percent; `versus` replaced per armour.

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
