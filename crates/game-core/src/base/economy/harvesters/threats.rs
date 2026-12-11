//! How harvesters on the world notice threats and react to fresh ones (see [`economy`]).

use alloc::vec::Vec;

use crate::base::economy::{self, Threat};
use crate::fx::FxVec;
use crate::rules::PlayerId;
use crate::units::combat::{self, Target};
use crate::world::World;

impl World {
    /// Notes a threat for the owner of harvester `i` around every armed enemy unit, then
    /// every armed enemy building (around its [`muzzle`](combat::muzzle)), that they see
    /// and whose weapon range plus the threat margin covers the harvester, in id order (see
    /// [`economy`]).
    pub(super) fn spot_threats(&mut self, i: usize) {
        let (owner, pos) = (self.units[i].owner, self.units[i].pos);
        let margin = self.rules.threat_margin;
        let threat = |centre, range, seen: bool| {
            let threat = Threat {
                owner,
                centre,
                reach: range + margin,
                seen: self.tick(),
            };
            (threat.covers(pos) && seen).then_some(threat)
        };
        let units = (self.units.iter())
            .filter(|u| u.owner != owner)
            .filter_map(|u| {
                let range = self.rules.unit_weapon(u.kind)?.range;
                threat(u.pos, range, self.sees(owner, Target::Unit(u.id)))
            });
        let buildings = (self.buildings.iter())
            .filter(|b| b.owner != owner)
            .filter_map(|b| {
                let range = self.rules.building_weapon(b.kind)?.range;
                let seen = self.sees(owner, Target::Building(b.id));
                threat(combat::muzzle(b), range, seen)
            });
        let spotted: Vec<Threat> = units.chain(buildings).collect();
        for threat in spotted {
            economy::note_threat(&mut self.threats, threat);
        }
    }

    /// Whether harvester `i` stands in a fresh threat ([`World::in_fresh_threat`]) and its way
    /// leads deeper in: the neighbouring tile in the direction of its next waypoint is nearer
    /// that threat's centre than its own tile is (the rule its route search follows).
    pub(super) fn heading_into_fire(&self, i: usize) -> bool {
        let unit = &self.units[i];
        let Some(&next) = unit.path.first() else {
            return false;
        };
        let (x, y) = unit.pos.tile();
        let (nx, ny) = next.tile();
        let step = (x + (nx - x).signum(), y + (ny - y).signum());
        let (here, ahead) = (FxVec::tile_center(x, y), FxVec::tile_center(step.0, step.1));
        self.threats.iter().any(|t| {
            t.owner == unit.owner
                && t.seen + 1 >= self.tick()
                && t.covers(unit.pos)
                && economy::distance_sq(t.centre, ahead) < economy::distance_sq(t.centre, here)
        })
    }

    /// The threats on record to `owner`'s harvesters, in the order they were first noted.
    pub(super) fn threats_to(&self, owner: PlayerId) -> Vec<Threat> {
        self.threats
            .iter()
            .filter(|t| t.owner == owner)
            .copied()
            .collect()
    }

    /// Whether `point` lies in a threat to `owner`'s harvesters noted this tick or the last.
    pub(super) fn in_fresh_threat(&self, owner: PlayerId, point: FxVec) -> bool {
        self.threats
            .iter()
            .any(|t| t.owner == owner && t.seen + 1 >= self.tick() && t.covers(point))
    }
}
