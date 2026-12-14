//! The rules' part of the world checksum ([`Rules::hash`]).

use super::{Flight, Recipe, Rules, WeaponKind};
use crate::world::Fnv1a;

impl Rules {
    /// A 64-bit FNV-1a hash of every value in the tables, the same on every platform. Feeds,
    /// as little-endian bytes: the unit count (`u64`), then per unit its name (length as
    /// `u64`, then UTF-8 bytes), speed (raw `i32`) and harvester stats (`u8` `0` for none, or
    /// `1` followed by capacity, gather and unload rate as `u32`), recipe, health (`u32`),
    /// armour (`u16`), weapon (`u8` `0` for none, or `1` and the kind as `u16`) and sight
    /// (`i32`); the building count (`u64`), then per building its name, footprint width and
    /// height (`i32`), refinery flag (`u8`), power (`i32`), recipe, health (`u32`), armour
    /// (`u16`), sight (`i32`), weapon (as a unit's) and wall flag (`u8`); then `build_distance`
    /// (`i32`) and `low_power_min_speed` (`u32`); the armour count (`u64`) and each name; the
    /// weapon count (`u64`), then per weapon its name, damage (`u32`), range, reload (`u32`),
    /// projectile speed, the versus count (`u64`) and each percentage (`u32`); then `chase_range`,
    /// `wreck_ticks` and `ruin_ticks` (`u32`), `threat_margin` and `threat_ticks` (`u32`); the high
    /// ground's `sight` (`i32`) and `range`; then the storm: `u8` `0` for none, or `1` followed by
    /// its radius, speed, damage and interval (`u32`), the versus count (`u64`) and each percentage
    /// (`u32`), the duration and the calm (`u32`); then the base levels: `u8` `0` for none, or `1`
    /// followed by where they are made (`u16`), the upgrade count (`u64`) and per upgrade its cost
    /// and ticks (`u32`), the needed building count (`u64`) and each one (`u16`). A recipe is `u8`
    /// `0` for none, or `1` followed by `made_at` (`u16`), cost and ticks (`u32`) and `needs_base`
    /// (`u8`).
    #[must_use]
    pub fn hash(&self) -> u64 {
        let mut hash = Fnv1a::new();
        hash.u64(self.units.len() as u64);
        for unit in &self.units {
            hash.str(&unit.name);
            hash.fx(unit.speed);
            match unit.harvester {
                None => hash.u8(0),
                Some(h) => {
                    hash.u8(1);
                    hash.u32(h.capacity);
                    hash.u32(h.gather_rate);
                    hash.u32(h.unload_rate);
                }
            }
            hash_recipe(&mut hash, unit.recipe);
            hash.u32(unit.health);
            hash.u16(unit.armour.0);
            hash_weapon(&mut hash, unit.weapon);
            hash.i32(unit.sight);
        }
        hash.u64(self.buildings.len() as u64);
        for building in &self.buildings {
            hash.str(&building.name);
            hash.i32(building.width);
            hash.i32(building.height);
            hash.u8(u8::from(building.refinery));
            hash.i32(building.power);
            hash_recipe(&mut hash, building.recipe);
            hash.u32(building.health);
            hash.u16(building.armour.0);
            hash.i32(building.sight);
            hash_weapon(&mut hash, building.weapon);
            hash.u8(u8::from(building.wall));
        }
        hash.i32(self.build_distance);
        hash.u32(self.low_power_min_speed);
        hash.u64(self.armours.len() as u64);
        for armour in &self.armours {
            hash.str(armour);
        }
        hash.u64(self.weapons.len() as u64);
        for weapon in &self.weapons {
            hash.str(&weapon.name);
            hash.u32(weapon.damage);
            hash.fx(weapon.range);
            hash.u32(weapon.reload);
            hash.fx(weapon.projectile_speed);
            match weapon.flight {
                Flight::Direct => hash.u8(0),
                Flight::Arc { rise, hit_radius } => {
                    hash.u8(1);
                    hash.fx(rise);
                    hash.fx(hit_radius);
                }
            }
            hash.u64(weapon.versus.len() as u64);
            for &pct in &weapon.versus {
                hash.u32(pct);
            }
        }
        hash.fx(self.chase_range);
        hash.u32(self.wreck_ticks);
        hash.u32(self.ruin_ticks);
        hash.fx(self.threat_margin);
        hash.u32(self.threat_ticks);
        hash.i32(self.high_ground.sight);
        hash.fx(self.high_ground.range);
        match &self.storm {
            None => hash.u8(0),
            Some(storm) => {
                hash.u8(1);
                hash.fx(storm.radius);
                hash.fx(storm.speed);
                hash.u32(storm.damage);
                hash.u32(storm.interval);
                hash.u64(storm.versus.len() as u64);
                for &pct in &storm.versus {
                    hash.u32(pct);
                }
                hash.u32(storm.duration);
                hash.u32(storm.calm);
            }
        }
        match &self.base_levels {
            None => hash.u8(0),
            Some(levels) => {
                hash.u8(1);
                hash.u16(levels.at.0);
                hash.u64(levels.upgrades.len() as u64);
                for upgrade in &levels.upgrades {
                    hash.u32(upgrade.cost);
                    hash.u32(upgrade.ticks);
                    hash.u64(upgrade.needs.len() as u64);
                    for kind in &upgrade.needs {
                        hash.u16(kind.0);
                    }
                }
            }
        }
        hash.finish()
    }
}

/// Feeds an optional weapon kind, as [`Rules::hash`] describes.
fn hash_weapon(hash: &mut Fnv1a, weapon: Option<WeaponKind>) {
    match weapon {
        None => hash.u8(0),
        Some(w) => {
            hash.u8(1);
            hash.u16(w.0);
        }
    }
}

/// Feeds an optional recipe, as [`Rules::hash`] describes.
fn hash_recipe(hash: &mut Fnv1a, recipe: Option<Recipe>) {
    match recipe {
        None => hash.u8(0),
        Some(r) => {
            hash.u8(1);
            hash.u16(r.made_at.0);
            hash.u32(r.cost);
            hash.u32(r.ticks);
            hash.u8(r.needs_base.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fx::Fx;
    use crate::rules::ArmourKind;
    use crate::rules::BuildingKind;
    use crate::rules::tests::rules;

    fn lob(rise: Fx, hit_radius: Fx) -> Flight {
        Flight::Arc { rise, hit_radius }
    }

    #[test]
    fn every_value_changes_the_hash() {
        let base = rules().hash();
        assert_eq!(base, rules().hash());
        let changes: [fn(&mut Rules); 41] = [
            |r| r.units[0].health += 1,
            |r| r.units[0].armour = ArmourKind(1),
            |r| r.units[0].weapon = None,
            |r| r.units[1].weapon = Some(WeaponKind(0)),
            |r| r.buildings[0].health += 1,
            |r| r.buildings[0].armour = ArmourKind(0),
            |r| r.armours[0].push('x'),
            |r| r.weapons[0].damage += 1,
            |r| r.weapons[0].range += Fx::EPSILON,
            |r| r.weapons[0].reload += 1,
            |r| r.weapons[0].projectile_speed += Fx::EPSILON,
            |r| r.weapons[0].flight = lob(Fx::ONE, Fx::HALF),
            |r| r.weapons[0].flight = lob(Fx::ZERO, Fx::HALF),
            |r| r.weapons[0].flight = lob(Fx::ONE, Fx::ONE),
            |r| r.weapons[0].versus[1] += 1,
            |r| r.buildings[1].power += 1,
            |r| r.low_power_min_speed += 1,
            |r| r.units[0].recipe = None,
            |r| r.units[0].recipe.as_mut().unwrap().cost += 1,
            |r| r.units[0].recipe.as_mut().unwrap().ticks += 1,
            |r| r.units[0].recipe.as_mut().unwrap().made_at = BuildingKind(1),
            |r| r.buildings[0].recipe = r.buildings[1].recipe,
            |r| r.units[0].speed += Fx::EPSILON,
            |r| r.units[1].harvester = None,
            |r| r.units[1].harvester.as_mut().unwrap().capacity += 1,
            |r| r.units[1].harvester.as_mut().unwrap().gather_rate += 1,
            |r| r.units[1].harvester.as_mut().unwrap().unload_rate += 1,
            |r| r.buildings[1].refinery = false,
            |r| r.units[0].name.push('x'),
            |r| r.buildings[0].width += 1,
            |r| r.buildings[2].height += 1,
            |r| r.build_distance += 1,
            |r| {
                r.buildings.pop();
            },
            |r| r.chase_range += Fx::EPSILON,
            |r| r.wreck_ticks += 1,
            |r| r.ruin_ticks += 1,
            |r| r.threat_margin += Fx::EPSILON,
            |r| r.threat_ticks += 1,
            |r| r.high_ground.sight += 1,
            |r| r.high_ground.range += Fx::EPSILON,
            |r| r.weapons.clear(),
        ];
        for change in changes {
            let mut r = rules();
            change(&mut r);
            assert_ne!(r.hash(), base, "{r:?}");
        }
        // Names are length-prefixed, so moving a character between names changes the hash.
        let mut a = rules();
        a.buildings[0].name = "yardp".into();
        a.buildings[1].name = "lant".into();
        assert_ne!(a.hash(), base);
    }
}
