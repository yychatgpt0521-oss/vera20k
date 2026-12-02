//! Independent per-building production queues (`[General] PerFactoryQueues=yes`).
//!
//! When enabled in a match's ruleset:
//! - Every production building owns its own independent queue via
//!   `FactoryHolder::PlayerBuilding(building_id, category)`.
//! - Construction Yards follow the YR / C&C 3 dual-queue rule: each Construction
//!   Yard has an independent `Building` queue AND an independent `Defense` queue.
//! - Each independent factory builds at single-factory speed (`factory_count = 1`)
//!   so building multiple factories scales parallelism linearly without stacking
//!   `MultipleFactory=` speed multipliers.
//! - `ALL` mode load-balances new orders onto the eligible factory with the
//!   lowest remaining build load (optionally scoped to battlefield-selected
//!   factories or a specific building type).
//! - Completed mobile units exit directly from the specific factory building
//!   that built them.
//! - Destroying, selling, or capturing a factory building abandons and refunds
//!   only that building's queue(s), leaving all other factories untouched.
//!
//! ## Dependency rules
//! - Part of `sim/` — NEVER depends on `render/`, `ui/`, `audio/`, or `net/`.

use crate::map::entities::EntityCategory;
use crate::rules::object_type::ObjectCategory;
use crate::rules::overlay_types::OverlayTypeRegistry;
use crate::rules::ruleset::RuleSet;
use crate::sim::ai_base_building::BuildingExit;
use crate::sim::command::CommandRefusal;
use crate::sim::game_entity::GameEntity;
use crate::sim::intern::{InternKey, InternedId};
use crate::sim::mission::{MissionId, MissionType};
use crate::sim::world::{FrameEffects, SimSoundEvent, Simulation, cost_of, entity_object_type, owner_is_human};

fn is_entity_selling(entity: &GameEntity) -> bool {
    let selling = MissionId::from_known(MissionType::Selling);
    entity.mission.effective() == selling || entity.mission.queued() == selling
}

use super::can_build::{check_build_limit, eligible_factory_buildings};
use super::factory::{
    EnqueueOutcome, FactoryHolder, PRODUCTION_STEPS, held_time_to_build_with_speed,
};
use super::factory_lifecycle::{
    BuiltObject, abandon_production, record_last_built, settle_abandoned, start_active_production,
};
use super::production_queue::exit_produced_object;
use super::production_tech::{factory_category_for_building, production_category_for_object};
use super::production_types::ProductionCategory;
use super::CancelOutcome;

/// Read-only projection of one player factory building's queue slot for the
/// client's ①＋② Type-Grouped Bar & Floating Factory Drawer UI.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerFactorySlotView {
    pub building_id: u64,
    pub type_id: InternedId,
    pub display_name: String,
    /// Native factory category of the building (`Building`, `Infantry`, `Vehicle`, `Aircraft`, `Ship`).
    pub factory_category: ProductionCategory,
    /// Queue slot category: identical to `factory_category`, except each
    /// Construction Yard emits both a `Building` slot and a `Defense` slot.
    pub queue_category: ProductionCategory,
    pub is_primary: bool,
    pub active_type_id: Option<InternedId>,
    pub active_display_name: Option<String>,
    pub progress: f32,
    pub is_ready: bool,
    pub is_on_hold: bool,
    pub queued_count: usize,
    pub world_cell: (u16, u16),
}

/// All live owned factory slots for `owner`, in deterministic house building
/// order. Each Construction Yard emits both a `Building` slot and a `Defense`
/// slot (YR / C&C 3 dual-queue rule).
pub fn player_factory_slots_for_owner(
    sim: &Simulation,
    rules: &RuleSet,
    owner: &str,
) -> Vec<PlayerFactorySlotView> {
    let Some(owner_id) = sim.interner.get(owner) else {
        return Vec::new();
    };
    let Some(house) = sim.houses.get(&owner_id) else {
        return Vec::new();
    };
    let mut slots = Vec::new();
    for &building_id in house.base_projection().buildings() {
        let Some(entity) = sim.substrate.entities.get(building_id) else {
            continue;
        };
        if entity.category() != EntityCategory::Structure
            || entity.owner() != owner_id
            || entity.lifecycle.in_limbo()
            || !entity.lifecycle.object_alive()
            || is_entity_selling(entity)
        {
            continue;
        }
        let Some(object) = entity_object_type(&sim.interner, entity, rules) else {
            continue;
        };
        let Some(factory_category) = factory_category_for_building(object) else {
            continue;
        };
        let display_name = object
            .name
            .clone()
            .unwrap_or_else(|| sim.interner.resolve(entity.type_ref()).to_owned());
        let is_primary = sim.production.is_primary_factory(building_id);
        let world_cell = (entity.position.rx(), entity.position.ry());
        let categories: &[ProductionCategory] = if factory_category == ProductionCategory::Building {
            &[ProductionCategory::Building, ProductionCategory::Defense]
        } else {
            std::slice::from_ref(&factory_category)
        };
        for &queue_category in categories {
            let view = sim
                .production
                .factories()
                .player_building_view(building_id, queue_category);
            let active_type_id = view.as_ref().and_then(|v| v.object.map(|o| o.type_id));
            let active_display_name = active_type_id.map(|tid| {
                let name = sim.interner.resolve(tid);
                rules
                    .object(name)
                    .and_then(|o| o.name.clone())
                    .unwrap_or_else(|| name.to_owned())
            });
            let progress = view.as_ref().map_or(0.0, |v| {
                (f32::from(v.progress.min(PRODUCTION_STEPS)) / f32::from(PRODUCTION_STEPS))
                    .clamp(0.0, 1.0)
            });
            let is_ready = view
                .as_ref()
                .is_some_and(|v| v.complete_object().is_some());
            let is_on_hold = view
                .as_ref()
                .is_some_and(|v| v.object.is_some() && !v.is_running() && v.complete_object().is_none());
            let queued_count = view.as_ref().map_or(0, |v| {
                usize::from(v.object.is_some()) + v.queue.len()
            });
            slots.push(PlayerFactorySlotView {
                building_id,
                type_id: entity.type_ref(),
                display_name: display_name.clone(),
                factory_category,
                queue_category,
                is_primary,
                active_type_id,
                active_display_name,
                progress,
                is_ready,
                is_on_hold,
                queued_count,
                world_cell,
            });
        }
    }
    slots
}

/// Estimated remaining build work (in production steps) on one independent
/// factory holder, or `None` if its queue is already full.
fn holder_load(
    sim: &Simulation,
    holder: FactoryHolder,
    max_queued: i32,
    is_building: bool,
    building_queue: bool,
) -> Option<u64> {
    let Some(factory) = sim.production.factories().factory(holder) else {
        return Some(0);
    };
    let active_rem = match factory.object() {
        Some(_) => {
            if is_building && !building_queue {
                // Without BuildingProductionQueue, one Construction Yard builds
                // one building at a time in each of its Building/Defense slots.
                return None;
            }
            u64::from(PRODUCTION_STEPS.saturating_sub(factory.progress()))
        }
        None => 0,
    };
    let queued = factory.queue().len();
    if i32::try_from(queued).unwrap_or(i32::MAX) >= max_queued {
        return None;
    }
    Some(active_rem + (queued as u64) * u64::from(PRODUCTION_STEPS))
}

/// Start, resume, or enqueue `type_id` on an independent player factory
/// building. When `target_building` is `None`, load-balances across eligible
/// factories (optionally scoped to `scope_buildings`).
pub fn enqueue_at_factory<'k>(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner: impl Into<InternKey<'k>>,
    type_id: impl Into<InternKey<'k>>,
    target_building: Option<u64>,
    scope_buildings: &[u64],
    effects: &mut FrameEffects<'_>,
) -> Result<(), CommandRefusal> {
    let Some(obj) = sim.interner.key_object_type(type_id.into(), rules) else {
        return Err(CommandRefusal::Other);
    };
    let category = production_category_for_object(obj);
    let owner_id = sim.interner.intern_key(owner.into());
    let type_interned = sim.interner.intern(&obj.id);
    let is_building = obj.category == ObjectCategory::Building;
    let building_queue = rules.general.building_production_queue;

    if sim.session.current_house() == Some(owner_id) {
        sim.lifecycle_outputs.emit(
            crate::sim::world::LifecycleOutput::ProductionBeginAttempted {
                owner: owner_id,
                category,
                naval: obj.naval,
            },
        );
    }

    let eligible = eligible_factory_buildings(
        &sim.substrate.entities,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.production,
        &sim.session,
        &sim.debug_tools,
        &sim.houses,
        &sim.trigger_runtime,
        &sim.ext_modules,
        rules,
        owner_id,
        obj,
        true,
    );
    if eligible.is_empty() {
        return Err(CommandRefusal::Prerequisite);
    }

    // Narrow to explicit building or battlefield-selected scope when applicable.
    let candidates: Vec<u64> = if let Some(bid) = target_building {
        if !eligible.contains(&bid) {
            return Err(CommandRefusal::Prerequisite);
        }
        vec![bid]
    } else if !scope_buildings.is_empty() {
        let scoped: Vec<u64> = eligible
            .iter()
            .copied()
            .filter(|id| scope_buildings.contains(id))
            .collect();
        if scoped.is_empty() {
            eligible
        } else {
            scoped
        }
    } else {
        eligible
    };

    // If targeting a single building (or one candidate) that holds a suspended
    // build of the same type, resume it cleanly.
    if candidates.len() == 1 {
        let holder = FactoryHolder::PlayerBuilding(candidates[0], category);
        if let Some(factory) = sim.production.factories().factory(holder)
            && factory.suspended()
            && factory.progress() < PRODUCTION_STEPS
            && let Some(held) = factory.object()
            && held.type_id == type_interned
        {
            let time_to_build = held_time_to_build_with_speed(
                &sim.substrate.entities,
                &sim.interner,
                &sim.houses,
                &sim.power_states,
                sim.production.live_rules(),
                rules,
                held,
                true,
            );
            let frame = sim.session.binary_frame();
            let money = crate::sim::credit_income::available_money(&sim.houses, owner_id);
            sim.production
                .edit_factories()
                .resume(holder, time_to_build, frame, false, money);
            return Ok(());
        }
    }

    if !sim.module_allows_production(rules, owner_id, obj) {
        return Err(CommandRefusal::Vetoed);
    }

    // Load-balance across candidates: pick the factory with minimum remaining
    // build work (idle factories have load 0 and are always chosen first).
    // For Aircraft factories, also prefer airfields with remaining free dock
    // pads over already-saturated airfields so jets spread cleanly across pads.
    let max_queued = rules.general.maximum_queued_objects;
    let chosen = candidates
        .iter()
        .copied()
        .filter_map(|bid| {
            let holder = FactoryHolder::PlayerBuilding(bid, category);
            let load = holder_load(sim, holder, max_queued, is_building, building_queue)?;
            let pad_saturated = if category == ProductionCategory::Aircraft {
                let free_pads = sim.substrate.entities.get(bid).map_or(0, |e| {
                    let contacts = &e.seldom.radio_contacts;
                    (0..contacts.capacity())
                        .filter(|&i| contacts.slot(i).is_none())
                        .count()
                });
                let assigned = sim
                    .production
                    .factories()
                    .factory(holder)
                    .map_or(0, |f| usize::from(f.object().is_some()) + f.queue().len());
                assigned >= free_pads
            } else {
                false
            };
            Some((pad_saturated, load, bid))
        })
        .min_by_key(|&(pad_saturated, load, bid)| (pad_saturated, load, bid))
        .map(|(_, _, bid)| bid);
    let Some(building_id) = chosen else {
        // When all candidate factories are busy/paused (e.g. multiple ConYards
        // holding paused copies of this building), clicking the cameo resumes
        // the first paused copy of `type_interned` instead of refusing.
        for &bid in &candidates {
            let holder = FactoryHolder::PlayerBuilding(bid, category);
            if let Some(factory) = sim.production.factories().factory(holder)
                && factory.suspended()
                && factory.progress() < PRODUCTION_STEPS
                && let Some(held) = factory.object()
                && held.type_id == type_interned
            {
                let time_to_build = held_time_to_build_with_speed(
                    &sim.substrate.entities,
                    &sim.interner,
                    &sim.houses,
                    &sim.power_states,
                    sim.production.live_rules(),
                    rules,
                    held,
                    true,
                );
                let frame = sim.session.binary_frame();
                let money = crate::sim::credit_income::available_money(&sim.houses, owner_id);
                sim.production
                    .edit_factories()
                    .resume(holder, time_to_build, frame, false, money);
                return Ok(());
            }
        }
        sim.sound_events
            .emit(SimSoundEvent::ProductionRefused { owner: owner_id });
        return Err(CommandRefusal::QueueFull);
    };

    let holder = FactoryHolder::PlayerBuilding(building_id, category);
    let cost = cost_of(&sim.interner, &sim.houses, owner_id, obj, rules);
    let at_build_limit = check_build_limit(
        &sim.substrate.entities,
        &sim.interner,
        &sim.type_tech_levels,
        &sim.production,
        &sim.session,
        &sim.debug_tools,
        &sim.houses,
        &sim.trigger_runtime,
        &sim.ext_modules,
        rules,
        owner_id,
        obj,
    );
    let outcome = sim.production.enqueue_at(
        holder,
        owner_id,
        category,
        type_interned,
        cost,
        max_queued,
        at_build_limit,
        false,
    );
    if outcome == EnqueueOutcome::AppendRefused {
        sim.sound_events
            .emit(SimSoundEvent::ProductionRefused { owner: owner_id });
        return Err(CommandRefusal::QueueFull);
    }
    if outcome == EnqueueOutcome::Started {
        start_active_production(sim, rules, holder, type_interned, effects, false)
            .expect("validated per-factory StartProduction type must construct one Techno");
    }
    Ok(())
}

/// Suspend (hold) running per-factory production on `target_building`, or on
/// running factories of `category` (matching `type_id` when specified).
pub(crate) fn suspend_at_factory<'k>(
    sim: &mut Simulation,
    owner: impl Into<InternKey<'k>>,
    category: ProductionCategory,
    target_building: Option<u64>,
    type_id: Option<InternedId>,
) -> bool {
    let Some(owner_id) = sim.interner.key_id(owner.into()) else {
        return false;
    };
    let frame = sim.session.binary_frame();
    if let Some(bid) = target_building {
        return sim.production.edit_factories().suspend_holder(
            FactoryHolder::PlayerBuilding(bid, category),
            frame,
            true,
        );
    }
    let holders: Vec<FactoryHolder> = sim
        .production
        .factories()
        .player_building_factories(owner_id, category)
        .filter(|(_, f)| {
            f.view().is_running()
                && type_id.is_none_or(|tid| f.object().is_some_and(|o| o.type_id == tid))
        })
        .map(|(bid, _)| FactoryHolder::PlayerBuilding(bid, category))
        .collect();
    let mut changed = false;
    for holder in holders {
        changed |= sim.production.edit_factories().suspend_holder(holder, frame, true);
    }
    changed
}

/// Cancel one queued/active copy (or `all` copies) of `type_id` on
/// `target_building`, or across scoped/all factories owned by `owner`.
pub fn cancel_at_factory<'k>(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner: impl Into<InternKey<'k>>,
    type_id: impl Into<InternKey<'k>>,
    target_building: Option<u64>,
    scope_buildings: &[u64],
    all: bool,
    effects: &mut FrameEffects<'_>,
) -> bool {
    let Some(obj) = sim.interner.key_object_type(type_id.into(), rules) else {
        return false;
    };
    let category = production_category_for_object(obj);
    let Some(owner_id) = sim.interner.key_id(owner.into()) else {
        return false;
    };
    let type_interned = sim.interner.intern(&obj.id);
    let build_cat = obj
        .build_cat
        .filter(|_| obj.category == ObjectCategory::Building);
    let building_queue = rules.general.building_production_queue;

    let mut targets: Vec<u64> = if let Some(bid) = target_building {
        vec![bid]
    } else {
        let mut all_matching: Vec<(usize, u16, u64)> = sim
            .production
            .factories()
            .player_building_factories(owner_id, category)
            .filter_map(|(bid, f)| {
                let queued = f.queue().iter().filter(|e| e.type_id == type_interned).count();
                let active = f.object().is_some_and(|o| o.type_id == type_interned);
                (queued > 0 || active).then_some((queued, f.progress(), bid))
            })
            .collect();
        if !scope_buildings.is_empty() {
            let scoped: Vec<_> = all_matching
                .iter()
                .copied()
                .filter(|(_, _, bid)| scope_buildings.contains(bid))
                .collect();
            if !scoped.is_empty() {
                all_matching = scoped;
            }
        }
        if all {
            all_matching.into_iter().map(|(_, _, bid)| bid).collect()
        } else {
            // Single right-click cancels from the factory with the most queued
            // copies first; if none are queued, cancels the active build with
            // the least progress (preserving nearly-finished builds).
            all_matching.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(b.2.cmp(&a.2)));
            all_matching.into_iter().take(1).map(|(_, _, bid)| bid).collect()
        }
    };
    targets.dedup();

    let mut any_cancelled = false;
    for bid in targets {
        let holder = FactoryHolder::PlayerBuilding(bid, category);
        let outcome = sim.production.edit_factories().cancel_one_holder(
            holder,
            Some(type_interned),
            all,
            build_cat,
            building_queue,
        );
        match outcome {
            CancelOutcome::NoMatch => {}
            CancelOutcome::QueuedRemoved => any_cancelled = true,
            CancelOutcome::AdmittedEmpty | CancelOutcome::AbandonedActive(_) => {
                any_cancelled = true;
                if let CancelOutcome::AbandonedActive(abandoned) = outcome {
                    settle_abandoned(sim, rules, owner_id, holder, abandoned, effects);
                }
                promote_or_remove_holder(sim, rules, owner_id, holder, effects);
            }
        }
    }
    any_cancelled
}

/// Promote the next queued item on `holder`, or remove the holder when empty.
pub(super) fn promote_or_remove_holder(
    sim: &mut Simulation,
    rules: &RuleSet,
    owner_id: InternedId,
    holder: FactoryHolder,
    effects: &mut FrameEffects<'_>,
) {
    let FactoryHolder::PlayerBuilding(building_id, category) = holder else {
        return;
    };
    let still_alive = sim.substrate.entities.get(building_id).is_some_and(|e| {
        e.category() == EntityCategory::Structure
            && e.owner() == owner_id
            && !e.lifecycle.in_limbo()
            && e.lifecycle.object_alive()
            && !is_entity_selling(e)
    });
    if !still_alive {
        sim.production.edit_factories().remove_factory(holder);
        return;
    }
    while let Some(next_type) = sim
        .production
        .edit_factories()
        .start_next_queued_holder(holder)
    {
        let Some(obj) = sim
            .interner
            .object_type_in_category(next_type, category.object_category(), rules)
        else {
            continue;
        };
        let cost = cost_of(&sim.interner, &sim.houses, owner_id, obj, rules);
        let at_build_limit = check_build_limit(
            &sim.substrate.entities,
            &sim.interner,
            &sim.type_tech_levels,
            &sim.production,
            &sim.session,
            &sim.debug_tools,
            &sim.houses,
            &sim.trigger_runtime,
            &sim.ext_modules,
            rules,
            owner_id,
            obj,
        );
        let outcome = sim.production.enqueue_at(
            holder,
            owner_id,
            category,
            next_type,
            cost,
            rules.general.maximum_queued_objects,
            at_build_limit,
            true,
        );
        if outcome == EnqueueOutcome::Started {
            let _ = start_active_production(sim, rules, holder, next_type, effects, false);
            return;
        }
    }
    if sim
        .production
        .factories()
        .factory(holder)
        .is_some_and(|f| f.object().is_none() && f.queue().is_empty())
    {
        sim.production.edit_factories().remove_factory(holder);
    }
}

/// Publish completion notifications (`EVA_ConstructionComplete` + ready-tab
/// building reference) once per completed structure held in an independent
/// `FactoryHolder::PlayerBuilding` queue.
pub(crate) fn publish_completed_per_factory_buildings(sim: &mut Simulation, rules: &RuleSet) {
    if !rules.general.per_factory_queues {
        return;
    }
    let ready: Vec<(FactoryHolder, InternedId, ProductionCategory, InternedId, Option<u64>)> = sim
        .production
        .factories()
        .holders_insertion_ordered()
        .filter_map(|(holder, f)| {
            let FactoryHolder::PlayerBuilding(_, category) = holder else {
                return None;
            };
            if !matches!(
                category,
                ProductionCategory::Building | ProductionCategory::Defense
            ) {
                return None;
            }
            if f.progress() < PRODUCTION_STEPS {
                return None;
            }
            let obj = f.object()?;
            if obj.completion_accounted {
                return None;
            }
            Some((holder, f.owner(), category, obj.type_id, obj.entity_id))
        })
        .collect();

    for (holder, owner_id, category, type_id, entity_id) in ready {
        if !sim
            .production
            .edit_factories()
            .account_completed_holder_once(holder)
        {
            continue;
        }
        if sim
            .interner
            .object_type_in_category(type_id, category.object_category(), rules)
            .is_some_and(|obj| obj.category == ObjectCategory::Building)
        {
            sim.sound_events.emit(SimSoundEvent::BuildingComplete {
                owner: owner_id,
                type_id,
            });
        }
        if let Some(stable_id) = entity_id
            && sim.substrate.entities.get(stable_id).is_some_and(|e| {
                e.category() == EntityCategory::Structure
            })
        {
            sim.lifecycle_outputs.emit(
                crate::sim::world::LifecycleOutput::ProductionBuildingReady {
                    owner: owner_id,
                    category,
                    stable_id,
                },
            );
        }
    }
}

/// Deliver every completed mobile unit from `FactoryHolder::PlayerBuilding`
/// directly through its own factory building's exit, then promote that
/// building's next queued unit. Called deterministically after `step_factories`.
pub(crate) fn deliver_completed_per_factory_mobiles(
    sim: &mut Simulation,
    rules: &RuleSet,
    overlay_registry: Option<&OverlayTypeRegistry>,
    effects: &mut FrameEffects<'_>,
) {
    if !rules.general.per_factory_queues {
        return;
    }
    let ready: Vec<(FactoryHolder, u64, InternedId, ProductionCategory, InternedId, u64)> = sim
        .production
        .factories()
        .holders_insertion_ordered()
        .filter_map(|(holder, f)| {
            let FactoryHolder::PlayerBuilding(building_id, category) = holder else {
                return None;
            };
            if matches!(
                category,
                ProductionCategory::Building | ProductionCategory::Defense
            ) {
                return None;
            }
            if f.progress() < PRODUCTION_STEPS {
                return None;
            }
            let obj = f.object()?;
            let entity_id = obj.entity_id?;
            Some((holder, building_id, f.owner(), category, obj.type_id, entity_id))
        })
        .collect();

    for (holder, building_id, owner_id, category, product_type_id, entity_id) in ready {
        let building_ok = sim.substrate.entities.get(building_id).is_some_and(|e| {
            e.category() == EntityCategory::Structure
                && e.owner() == owner_id
                && !e.lifecycle.in_limbo()
                && e.lifecycle.object_alive()
                && !is_entity_selling(e)
        });
        if !building_ok {
            abandon_production(sim, rules, holder, owner_id, effects);
            continue;
        }
        let mut delivery_building_id = building_id;
        let mut exit = exit_produced_object(
            sim,
            rules,
            building_id,
            entity_id,
            (0, 0),
            overlay_registry,
            effects,
        );
        // If an airfield's dock pads filled up while an aircraft was building,
        // fall back to another eligible online airfield with a free pad.
        if exit != BuildingExit::Placed
            && category == ProductionCategory::Aircraft
            && let Some(obj) = sim
                .interner
                .object_type_in_category(product_type_id, category.object_category(), rules)
        {
            let alts = eligible_factory_buildings(
                &sim.substrate.entities,
                &sim.interner,
                &sim.type_tech_levels,
                &sim.production,
                &sim.session,
                &sim.debug_tools,
                &sim.houses,
                &sim.trigger_runtime,
                &sim.ext_modules,
                rules,
                owner_id,
                obj,
                true,
            );
            for alt_id in alts {
                if alt_id == building_id {
                    continue;
                }
                let has_pad = sim
                    .substrate
                    .entities
                    .get(alt_id)
                    .is_some_and(|e| e.seldom.radio_contacts.has_free_or(entity_id));
                if !has_pad {
                    continue;
                }
                let alt_exit = exit_produced_object(
                    sim,
                    rules,
                    alt_id,
                    entity_id,
                    (0, 0),
                    overlay_registry,
                    effects,
                );
                if alt_exit == BuildingExit::Placed {
                    exit = alt_exit;
                    delivery_building_id = alt_id;
                    break;
                }
            }
        }
        if exit == BuildingExit::Placed {
            if owner_is_human(&sim.session, &sim.houses, owner_id)
                && let Some(factory_entity) = sim.substrate.entities.get(delivery_building_id)
            {
                let coords = crate::sim::movement::ground_pose::object_get_coords(
                    factory_entity,
                    sim.resolved_terrain.as_ref(),
                );
                sim.sound_events.emit(SimSoundEvent::UnitComplete {
                    owner: owner_id,
                    type_id: product_type_id,
                    radar: crate::sim::radar::RadarEventRequest::new(
                        crate::sim::radar::RadarEventType::UnitReady,
                        crate::util::lepton::lepton_to_cell_packed(coords.x) as u16,
                        crate::util::lepton::lepton_to_cell_packed(coords.y) as u16,
                    ),
                });
            }
            sim.production
                .edit_factories()
                .complete_production_holder(holder, sim.session.binary_frame());
            let built = BuiltObject::capture(&sim.substrate.entities, entity_id);
            record_last_built(
                &sim.interner,
                &mut sim.sound_events,
                &mut sim.houses,
                rules,
                owner_id,
                built,
            );
            sim.raise_module_birth(rules, effects, entity_id, Some(delivery_building_id));
            promote_or_remove_holder(sim, rules, owner_id, holder, effects);
        }
    }
}

/// Abandon and refund ONLY `building_id`'s independent player-building queues
/// when that building is destroyed, sold, or captured.
pub(crate) fn cleanup_building(
    sim: &mut Simulation,
    rules: &RuleSet,
    building_id: u64,
    effects: &mut FrameEffects<'_>,
) {
    let holders: Vec<(FactoryHolder, InternedId)> = sim
        .production
        .factories()
        .holders_insertion_ordered()
        .filter_map(|(holder, factory)| match holder {
            FactoryHolder::PlayerBuilding(bid, _) if bid == building_id => {
                Some((holder, factory.owner()))
            }
            _ => None,
        })
        .collect();
    for (holder, owner_id) in holders {
        abandon_production(sim, rules, holder, owner_id, effects);
    }
}

#[cfg(all(test, tests_sim_production))]
mod tests {
    use super::*;
    use crate::rules::ini_parser::IniFile;
    use crate::sim::world::Simulation;

    const PER_FACTORY_RULES: &str = "\
        [General]\n\
        PerFactoryQueues=yes\n\
        BuildSpeed=0.5\n\
        MultipleFactory=0.5\n\
        MaximumQueuedObjects=10\n\
        [Countries]\n0=Americans\n\
        [Americans]\nName=Americans\nSide=GDI\n\
        [Sides]\nGDI=Americans\n\
        [BuildingTypes]\n0=GACNST\n1=GAWEAP\n2=GAPOWR\n3=GAPILL\n\
        [VehicleTypes]\n0=MTNK\n\
        [GACNST]\nName=ConYard\nOwner=Americans\nFactory=BuildingType\nBaseNormal=yes\nCost=3000\nStrength=1000\nTechLevel=1\nAdjacent=8\n\
        [GAWEAP]\nName=WarFactory\nOwner=Americans\nFactory=UnitType\nWeaponsFactory=yes\nCost=2000\nStrength=1000\nTechLevel=1\nPrerequisite=GACNST\n\
        [GAPOWR]\nName=PowerPlant\nOwner=Americans\nBuildCat=Power\nCost=800\nStrength=750\nTechLevel=1\nPrerequisite=GACNST\nAdjacent=8\nPower=200\n\
        [GAPILL]\nName=Pillbox\nOwner=Americans\nBuildCat=Combat\nCost=500\nStrength=400\nTechLevel=1\nPrerequisite=GACNST\nAdjacent=8\n\
        [MTNK]\nName=Grizzly\nOwner=Americans\nCost=700\nStrength=300\nTechLevel=1\nPrerequisite=GAWEAP\nSpeed=6\n\
        [Clear]\nBuildable=yes\n";

    fn setup_sim(per_factory: bool) -> (Simulation, RuleSet, InternedId) {
        let mut text = PER_FACTORY_RULES.to_owned();
        if !per_factory {
            text = text.replace("PerFactoryQueues=yes", "PerFactoryQueues=no");
        }
        let rules = RuleSet::from_ini(&IniFile::from_str(&text)).expect("rules");
        let mut sim = Simulation::with_seed(0x5046_5100);
        crate::sim::world::intern_rule_type_ids(&mut sim.interner, &rules);
        sim.resolve_type_handles(&rules);
        let owner = sim.intern("Americans");
        sim.houses.register(crate::sim::house_state::HouseState::new(
            owner, 0, None, true, 50_000, 10,
        ));
        crate::sim::arena_fixture::flat_ground(&mut sim, &rules);
        (sim, rules, owner)
    }

    fn place_building(
        sim: &mut Simulation,
        rules: &RuleSet,
        id: u64,
        kind: &str,
        cell: (u16, u16),
    ) -> u64 {
        super::super::tests::spawn_structure(sim, rules, id, "Americans", kind, cell.0, cell.1);
        id
    }

    #[test]
    fn two_construction_yards_run_yr_dual_queues_independently() {
        let (mut sim, rules, owner) = setup_sim(true);
        let cy1 = place_building(&mut sim, &rules, 1, "GACNST", (10, 10));
        let cy2 = place_building(&mut sim, &rules, 2, "GACNST", (20, 10));
        let mut effects = FrameEffects::default();

        // CY1 starts Building + Defense simultaneously (YR / C&C 3 dual-queue).
        enqueue_at_factory(&mut sim, &rules, owner, "GAPOWR", Some(cy1), &[], &mut effects)
            .expect("cy1 building");
        enqueue_at_factory(&mut sim, &rules, owner, "GAPILL", Some(cy1), &[], &mut effects)
            .expect("cy1 defense");

        // CY2 ALSO starts Building + Defense independently = 4 simultaneous structure queues!
        enqueue_at_factory(&mut sim, &rules, owner, "GAPOWR", Some(cy2), &[], &mut effects)
            .expect("cy2 building");
        enqueue_at_factory(&mut sim, &rules, owner, "GAPILL", Some(cy2), &[], &mut effects)
            .expect("cy2 defense");

        assert!(
            sim.production
                .factories()
                .player_building_view(cy1, ProductionCategory::Building)
                .is_some()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy1, ProductionCategory::Defense)
                .is_some()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy2, ProductionCategory::Building)
                .is_some()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy2, ProductionCategory::Defense)
                .is_some()
        );

        // Destroying CY1 cleans up ONLY CY1's queues; CY2 keeps both queues intact!
        cleanup_building(&mut sim, &rules, cy1, &mut effects);
        assert!(
            sim.production
                .factories()
                .player_building_view(cy1, ProductionCategory::Building)
                .is_none()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy1, ProductionCategory::Defense)
                .is_none()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy2, ProductionCategory::Building)
                .is_some()
        );
        assert!(
            sim.production
                .factories()
                .player_building_view(cy2, ProductionCategory::Defense)
                .is_some()
        );
    }

    #[test]
    fn all_mode_load_balances_evenly_and_uses_single_factory_speed() {
        let (mut sim, rules, owner) = setup_sim(true);
        let _cy = place_building(&mut sim, &rules, 1, "GACNST", (6, 6));
        let wf1 = place_building(&mut sim, &rules, 2, "GAWEAP", (10, 10));
        let wf2 = place_building(&mut sim, &rules, 3, "GAWEAP", (16, 10));
        let wf3 = place_building(&mut sim, &rules, 4, "GAWEAP", (22, 10));
        let mut effects = FrameEffects::default();

        // Queue 9 tanks in ALL mode -> distributed 3 / 3 / 3 across the 3 War Factories.
        for _ in 0..9 {
            enqueue_at_factory(&mut sim, &rules, owner, "MTNK", None, &[], &mut effects)
                .expect("enqueue tank");
        }
        for wf in [wf1, wf2, wf3] {
            let view = sim
                .production
                .factories()
                .player_building_view(wf, ProductionCategory::Vehicle)
                .expect("each war factory receives work");
            assert_eq!(1 + view.queue.len(), 3);
        }

        // Single-factory speed check: MultipleFactory=0.5 would halve build time in stock
        // with 3 factories, but per-factory mode must keep factory_count = 1.
        let mtnk = rules.object("MTNK").unwrap();
        let single_time = super::super::factory::object_time_to_build_with_speed(
            &sim.interner,
            &sim.houses,
            &sim.power_states,
            sim.production.live_rules(),
            &rules,
            owner,
            mtnk,
            true,
        );
        let multi_time = super::super::factory::object_time_to_build_with_speed(
            &sim.interner,
            &sim.houses,
            &sim.power_states,
            sim.production.live_rules(),
            &rules,
            owner,
            mtnk,
            false,
        );
        assert!(
            single_time > multi_time,
            "single-factory speed ({single_time}) must not stack MultipleFactory ({multi_time})"
        );
        let wf1_rate = sim
            .production
            .factories()
            .factory(FactoryHolder::PlayerBuilding(
                wf1,
                ProductionCategory::Vehicle,
            ))
            .unwrap()
            .step_rate_frames();
        let expected_rate = (single_time / i32::from(PRODUCTION_STEPS)).clamp(1, 255) as u16;
        assert_eq!(wf1_rate, expected_rate);

        // Battlefield-selected scope restricts new orders to ONLY wf2.
        enqueue_at_factory(&mut sim, &rules, owner, "MTNK", None, &[wf2], &mut effects)
            .expect("scoped enqueue");
        assert_eq!(
            1 + sim
                .production
                .factories()
                .player_building_view(wf2, ProductionCategory::Vehicle)
                .unwrap()
                .queue
                .len(),
            4
        );
        assert_eq!(
            1 + sim
                .production
                .factories()
                .player_building_view(wf1, ProductionCategory::Vehicle)
                .unwrap()
                .queue
                .len(),
            3
        );
    }

    #[test]
    fn two_war_factories_deliver_mobiles_from_own_doors_independently() {
        let (mut sim, rules, owner) = setup_sim(true);
        let _cy = place_building(&mut sim, &rules, 1, "GACNST", (4, 4));
        let wf_west = place_building(&mut sim, &rules, 2, "GAWEAP", (8, 8));
        let wf_east = place_building(&mut sim, &rules, 3, "GAWEAP", (24, 24));
        let mut effects = FrameEffects::default();

        enqueue_at_factory(
            &mut sim,
            &rules,
            owner,
            "MTNK",
            Some(wf_west),
            &[],
            &mut effects,
        )
        .expect("west wf tank");
        enqueue_at_factory(
            &mut sim,
            &rules,
            owner,
            "MTNK",
            Some(wf_east),
            &[],
            &mut effects,
        )
        .expect("east wf tank");

        // Advance full master frames until both tanks finish and roll out of their own factories.
        let mtnk_id = sim.intern("MTNK");
        for _ in 0..800 {
            let mut step_effects = FrameEffects::default();
            let _ = sim.advance_master_frame(
                &[],
                &rules,
                None,
                16,
                crate::sim::world::TickLane::Ordinary,
                false,
                &mut step_effects,
            );
        }

        let live_tanks: Vec<(u16, u16)> = sim
            .substrate
            .entities
            .ids_of_categories(|c| c == EntityCategory::Unit)
            .into_iter()
            .filter_map(|id| sim.substrate.entities.get(id))
            .filter(|e| {
                e.type_ref() == mtnk_id
                    && e.owner() == owner
                    && !e.lifecycle.in_limbo()
                    && e.lifecycle.object_alive()
            })
            .map(|e| (e.position.rx(), e.position.ry()))
            .collect();
        assert_eq!(live_tanks.len(), 2, "both factories must deliver a tank");
        assert!(
            live_tanks
                .iter()
                .any(|&(x, y)| x.abs_diff(8) <= 6 && y.abs_diff(8) <= 6),
            "expected one tank near west factory (8,8), got {live_tanks:?}"
        );
        assert!(
            live_tanks
                .iter()
                .any(|&(x, y)| x.abs_diff(24) <= 6 && y.abs_diff(24) <= 6),
            "expected one tank near east factory (24,24), got {live_tanks:?}"
        );
    }

    #[test]
    fn per_factory_buildings_complete_announce_and_place_via_place_record() {
        let (mut sim, rules, owner) = setup_sim(true);
        let cy1 = place_building(&mut sim, &rules, 1, "GACNST", (6, 6));
        let cy2 = place_building(&mut sim, &rules, 2, "GACNST", (14, 6));
        let mut effects = FrameEffects::default();

        // Queue one Power Plant on each of the two Construction Yards.
        enqueue_at_factory(&mut sim, &rules, owner, "GAPOWR", Some(cy1), &[], &mut effects)
            .expect("cy1 power plant");
        enqueue_at_factory(&mut sim, &rules, owner, "GAPOWR", Some(cy2), &[], &mut effects)
            .expect("cy2 power plant");

        // Advance full master frames until both buildings finish constructing.
        for _ in 0..800 {
            let mut step_effects = FrameEffects::default();
            let _ = sim.advance_master_frame(
                &[],
                &rules,
                None,
                16,
                crate::sim::world::TickLane::Ordinary,
                false,
                &mut step_effects,
            );
        }

        let ready_before = super::super::ready_buildings_for_owner(
            &sim.interner,
            &sim.production,
            &rules,
            "Americans",
        );
        assert!(
            !ready_before.is_empty(),
            "ready_buildings_for_owner must report completed per-factory buildings"
        );

        let powr_id = sim.intern("GAPOWR");
        let powr_obj = rules.object("GAPOWR").expect("GAPOWR rule");
        let sel = super::super::ProductionSelection::for_type(&rules, powr_obj)
            .expect("selection for GAPOWR");

        // Place building #1 via the exact `PlaceRecord` -> `place_production_with_overlays` path!
        let mut place_effects = FrameEffects::default();
        super::super::place_production_with_overlays(
            &mut sim,
            &rules,
            owner,
            super::super::ProductionPlacement::Selected {
                selection: sel,
                cell: (6, 12),
            },
            None,
            &mut place_effects,
        )
        .expect("first per-factory building must place cleanly");

        // Place building #2 from the second Construction Yard cleanly too!
        super::super::place_production_with_overlays(
            &mut sim,
            &rules,
            owner,
            super::super::ProductionPlacement::Selected {
                selection: sel,
                cell: (14, 12),
            },
            None,
            &mut place_effects,
        )
        .expect("second per-factory building must place cleanly");

        let live_power_plants = sim
            .substrate
            .entities
            .ids_of_categories(|c| c == EntityCategory::Structure)
            .into_iter()
            .filter_map(|id| sim.substrate.entities.get(id))
            .filter(|e| {
                e.type_ref() == powr_id
                    && e.owner() == owner
                    && !e.lifecycle.in_limbo()
                    && e.lifecycle.object_alive()
            })
            .count();
        assert_eq!(live_power_plants, 2, "both placed power plants must exist live on map");
    }
}
