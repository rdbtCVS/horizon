//! `Frog` registers no goals at all (its `FrogAi` swim activity only walks and
//! swims, and `Frog.travelInWater` adds no buoyancy), `HoglinAi.initCoreActivity`
//! holds `LookAtTargetSink` and `MoveToTargetSink` only, and nothing under
//! `monster/piglin/` registers a goal: none of them has a `FloatGoal`, so their
//! navigation's `canFloat` stays false and a jump in water is
//! `Mob.jumpInLiquid`'s 0.3 bounce, not a floater's 0.04. They stay under the
//! surface: the frog holds its depth (`Frog.travelInWater` has no gravity) and
//! the others sink, and the piglins and hoglins drown there (the frog and the
//! zoglin are in `#minecraft:can_breathe_under_water`, through
//! `#minecraft:undead` for the zoglin). The same absence keeps them under lava:
//! `FloatGoal.canUse` counts lava, so a floater bobs there instead of sinking.
use crate::mobs::{Mob, Species, goals::Cx};
use horizon_core::geometry::Vec3;
use std::sync::Arc;

/// The five, in the order the test reports them.
const SINKERS: [(&str, Species); 5] = [
    ("minecraft:frog", Species::Frog),
    ("minecraft:piglin", Species::Piglin),
    ("minecraft:piglin_brute", Species::PiglinBrute),
    ("minecraft:hoglin", Species::Hoglin),
    ("minecraft:zoglin", Species::Zoglin),
];

/// `FloatGoal.canUse` counts lava as well as deep water, and a floater's
/// `Mob.jumpInLiquid` is 0.04 a tick. A hoglin has no `FloatGoal`, so nothing
/// lifts it in the lava of a hoglin farm: it sinks the whole way to the
/// campfire, burning, instead of bobbing at the surface and dying there
/// (arismoko/horizon#18493). The old `FloatGoal` held it at the top with
/// `jumping` true, so its drop burned in the lava.
#[test]
fn a_hoglin_sinks_through_lava_instead_of_bobbing_at_the_surface() {
    let ran = crate::mobs::world::with_built_test_world(
        &[],
        |world, registry| {
            world
                .chunks
                .insert((0, 0), Arc::new(crate::chunk::Chunk::empty(0, 0)));
            let stone = registry.default_state("minecraft:stone").unwrap();
            let lava = registry.default_state("minecraft:lava").unwrap();
            let campfire = registry.default_state("minecraft:campfire").unwrap();
            for x in 0..=6 {
                for z in 0..=8 {
                    world.set(x, 59, z, stone).unwrap();
                    // A 3 x 5 farm pit: two lava blocks over campfires, with
                    // stone walls so the hoglin cannot walk out.
                    let in_pit = (2..=4).contains(&x) && (2..=6).contains(&z);
                    if in_pit {
                        world.set(x, 60, z, campfire).unwrap();
                        for y in 61..=62 {
                            world.set(x, y, z, lava).unwrap();
                        }
                    } else {
                        for y in 60..=62 {
                            world.set(x, y, z, stone).unwrap();
                        }
                    }
                }
            }
        },
        |w, types| {
            let kind = Arc::new(types.types["minecraft:hoglin"].clone());
            let mut m = Mob::new(1, kind, Vec3::new(3.5, 62.4, 4.5), 0.0);
            let mut events = Vec::new();
            m.update_fluids(w, &mut events);
            assert!(m.fluids.in_lava, "spawned in the lava");
            let start = m.position.y;
            let health = m.health;
            let mut test_level = crate::health::TestLevel::new(0);
            for _ in 0..80 {
                m.tick(w, &mut test_level.level(), &mut events);
            }
            // The whole point: without a `FloatGoal` nothing adds the 0.04
            // that would keep it at the surface. It reaches the campfire.
            assert!(
                m.position.y < start - 1.0,
                "bobbed at the surface: from {start} to {}",
                m.position.y
            );
            assert!(m.on_ground, "reached the campfire");
            // Lava ignites it and hurts it 4 every ten ticks, so it dies on
            // fire; a drop made there still cooks on the campfire.
            assert!(m.fire_ticks > 0, "the lava ignited it");
            assert!(m.health < health, "the lava hurt it");
            assert!(!m.ai.goals.has("Float"), "vanilla registers no FloatGoal");
            assert!(
                !m.ai.nav.can_float,
                "without a FloatGoal the navigation cannot float"
            );
        },
    );
    let _ = ran;
}

/// A `FloatGoal` sets the navigation floating and jumps 0.04 a tick in water,
/// which is what surfaces a mob. Vanilla gives these five none, so forty ticks
/// in a deep pool leave them under the surface: a frog where it started, the
/// other four lower. The piglins and the hoglin lose air there.
#[test]
fn frogs_piglins_hoglins_and_zoglins_do_not_float() {
    let ran = crate::mobs::world::with_built_test_world(
        &[],
        |world, registry| {
            world
                .chunks
                .insert((0, 0), Arc::new(crate::chunk::Chunk::empty(0, 0)));
            let stone = registry.default_state("minecraft:stone").unwrap();
            let water = registry.default_state("minecraft:water").unwrap();
            for x in 0..=7 {
                for z in 0..=7 {
                    world.set(x, 59, z, stone).unwrap();
                    for y in 60..=70 {
                        world.set(x, y, z, water).unwrap();
                    }
                }
            }
        },
        |w, types| {
            for (id, species) in SINKERS {
                let kind = Arc::new(types.types[id].clone());
                assert_eq!(kind.species, species);
                let mut m = Mob::new(1, kind, Vec3::new(4.5, 64.0, 4.5), 0.0);
                let mut events = Vec::new();
                m.update_fluids(w, &mut events);
                assert!(
                    m.fluids.in_water && m.fluids.eye_in_water,
                    "{id}: spawned under the surface"
                );
                let start = m.position.y;
                let mut test_level = crate::health::TestLevel::new(0);
                let mut goals = std::mem::take(&mut m.ai.goals);
                for _ in 0..40 {
                    // `LivingEntity.baseTick`: the fluids, then the air supply
                    // and drowning (`base_tick` owns both now).
                    super::base_tick(&mut m, w, &mut test_level.level(), &mut events);
                    {
                        let mut cx = Cx {
                            w,
                            level: &mut test_level.level(),
                            events: &mut events,
                        };
                        goals.tick(&mut m, &mut cx);
                    }
                    // Mob.serverAiStep's order for the jump: the goals' jump
                    // flag, JumpControl, `jumpInLiquid`, then travel.
                    m.jump_control_tick();
                    m.handle_jumping(w);
                    m.travel(w, &mut test_level.level(), Vec3::ZERO, &mut events);
                    m.update_fluids(w, &mut events);
                }
                m.ai.goals = goals;
                if species == Species::Frog {
                    // `Frog.travelInWater` adds neither lift nor gravity: a frog
                    // that stops in water keeps its depth.
                    assert!(
                        (m.position.y - start).abs() < 1.0e-9,
                        "{id}: moved off its depth in the water, from {start} to {}",
                        m.position.y
                    );
                } else {
                    // `Mob.jumpInLiquid` without a `FloatGoal` adds no 0.04, and
                    // `LivingEntity.travelInWater` sinks them.
                    assert!(
                        m.position.y < start,
                        "{id}: did not sink in the water, from {start} to {}",
                        m.position.y
                    );
                }
                // The frog is in `#minecraft:can_breathe_under_water` and the
                // zoglin in `#minecraft:undead`, which it lists; the piglins and
                // the hoglin are in neither and drown.
                if matches!(species, Species::Frog | Species::Zoglin) {
                    assert!(m.kind.flags.breathes_water, "{id}: breathes under water");
                    assert_eq!(m.air, 300, "{id}: holds its breath under water");
                } else {
                    // `LivingEntity.decreaseAirSupply` takes one a tick from the
                    // 300 a mob starts with.
                    assert_eq!(m.air, 260, "{id}: loses air under water");
                }
                assert!(
                    !m.ai.goals.has("Float"),
                    "{id}: vanilla registers no FloatGoal"
                );
                assert!(
                    !m.ai.nav.can_float,
                    "{id}: without a FloatGoal the navigation cannot float"
                );
            }
        },
    );
    let _ = ran;
}
