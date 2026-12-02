//! Scene-authored glTF blend states. One fixed clock drives all skeleton roots of an instance.

use std::collections::HashMap;

use bevy_animation::{
    graph::{AnimationGraph, AnimationGraphHandle, AnimationNodeIndex},
    AnimationClip, AnimationEvent, AnimationEventTrigger, AnimationPlayer,
};
use bevy_app::{App, FixedUpdate};
use bevy_asset::{AssetServer, Assets, Handle, LoadState};
use bevy_ecs::prelude::*;
use bevy_gltf::Gltf;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_time::{Fixed, Time};
use engine_assets::{importers::load_animated_gltf, SharedAssetRegistry};
use engine_core::{schedule::EngineFixedSet, AssetUuid};

use crate::{HydratedGltfModelRoot, SceneGltfModel};

/// A leaf of a state's blend node, addressed by the glTF `AnimationN` index.
#[derive(Clone, Debug, Reflect)]
pub struct ClipInput {
    /// Index in the model's imported animation catalogue.
    pub clip: usize,
    /// Relative blend weight.
    pub weight: f32,
}

/// An event on a state's timeline, in seconds from state entry.
#[derive(Clone, Debug, Reflect)]
pub struct TimelineKey {
    /// Local time, including either endpoint.
    pub time: f32,
    /// Argument for `on_animation_event(name)`, empty for sound only.
    pub name: String,
    /// Optional one-shot sound routed to SFX.
    pub sound: Option<AssetUuid>,
}

/// A pose blended from one or more clips. Shorter inputs hold their final pose.
#[derive(Clone, Debug, Reflect)]
pub struct BlendState {
    /// Display name.
    pub name: String,
    /// Weighted clip inputs.
    pub inputs: Vec<ClipInput>,
    /// Destination at the end of the longest input (self = loop, None = hold).
    pub next: Option<usize>,
    /// Keys dispatched once per crossing, per instance rather than per skeleton.
    pub events: Vec<TimelineKey>,
}

/// Persisted state machine for the [`SceneGltfModel`] on this entity.
#[derive(Component, Clone, Debug, Default, Reflect)]
#[reflect(Component, Default)]
#[require(Playback)]
pub struct ModelAnimation {
    /// Starting state index.
    pub initial: usize,
    /// Ordered blend states.
    pub states: Vec<BlendState>,
}

impl ModelAnimation {
    /// Returns the index of the authored [`BlendState`] whose [`BlendState::name`] matches `state`.
    #[must_use]
    pub fn state_index(&self, state: &str) -> Option<usize> {
        self.states.iter().position(|s| s.name == state)
    }
}

/// Validates that `entity` carries a [`ModelAnimation`] containing a state named `state`.
pub fn validate_model_state(world: &World, entity: Entity, state: &str) -> Result<usize, String> {
    let Some(machine) = world.get::<ModelAnimation>(entity) else {
        return Err(format!("entity {entity:?} has no ModelAnimation component"));
    };
    machine.state_index(state).ok_or_else(|| {
        let available: Vec<&str> = machine.states.iter().map(|s| s.name.as_str()).collect();
        format!(
            "model animation state '{state}' not found (available: [{}])",
            available.join(", ")
        )
    })
}

/// Switches `entity`'s active [`ModelAnimation`] blend state to `state` without recompiling
/// the underlying `AnimationGraph` or mutating the authored descriptor.
pub fn play_model_state(world: &mut World, entity: Entity, state: &str) -> Result<(), String> {
    let target = validate_model_state(world, entity, state)?;
    if let Some(mut playback) = world.get_mut::<Playback>(entity) {
        match &mut *playback {
            Playback::Idle { requested } | Playback::Loading { requested, .. } => {
                *requested = Some(target);
            }
            Playback::Ready { states, cursor, .. } => {
                if target >= states.len() {
                    return Err(format!(
                        "model animation state index {target} out of range (compiled states: {})",
                        states.len()
                    ));
                }
                if cursor.state != target || cursor.held {
                    cursor.state = target;
                    cursor.time = 0.0;
                    cursor.held = false;
                    cursor.entered = false;
                }
            }
        }
    } else if world.get_entity(entity).is_ok() {
        world
            .entity_mut(entity)
            .insert(Playback::Idle {
                requested: Some(target),
            });
    }
    Ok(())
}

/// Returns the name of the currently active (or queued) [`ModelAnimation`] state on `entity`.
#[must_use]
pub fn current_model_state(world: &World, entity: Entity) -> Option<String> {
    let machine = world.get::<ModelAnimation>(entity)?;
    let idx = match world.get::<Playback>(entity) {
        Some(Playback::Ready { cursor, .. }) => cursor.state,
        Some(Playback::Idle { requested } | Playback::Loading { requested, .. }) => {
            requested.unwrap_or(machine.initial)
        }
        None => machine.initial,
    };
    machine.states.get(idx).map(|s| s.name.clone())
}

/// Bevy animation event targeted at the owning model (not a transient glTF bone).
#[derive(Clone, Debug, AnimationEvent)]
pub struct ModelAnimationEvent {
    /// Authored marker name for the Rhai hook.
    pub name: String,
    /// Optional SFX asset UUID.
    pub sound: Option<AssetUuid>,
}

/// Gated by PIE Play / Step in the editor; always active in the player.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ModelAnimationSystems;

struct CompiledState {
    leaves: Vec<(AnimationNodeIndex, f32)>,
    duration: f64,
    keys: Vec<TimelineKey>,
    next: Option<usize>,
}

fn compile(
    machine: &ModelAnimation,
    catalogue: &[Handle<AnimationClip>],
    clips: &Assets<AnimationClip>,
) -> Result<(AnimationGraph, Vec<CompiledState>), String> {
    if machine.initial >= machine.states.len() {
        return Err("initial state is missing".into());
    }
    let mut graph = AnimationGraph::new();
    let mut compiled = Vec::new();
    for (i, state) in machine.states.iter().enumerate() {
        if state.next.is_some_and(|n| n >= machine.states.len()) {
            return Err(format!("state {i}: transition destination is missing"));
        }
        if !state.inputs.iter().any(|c| c.weight > 0.) {
            return Err(format!("state {i}: no positive input weights"));
        }
        let blend = graph.add_blend(1., graph.root);
        let mut duration = 0f64;
        let mut leaves = Vec::new();
        for input in &state.inputs {
            if !(0.0..=1.0).contains(&input.weight) {
                return Err(format!("state {i}: weight outside 0..1"));
            }
            let handle = catalogue
                .get(input.clip)
                .ok_or_else(|| format!("state {i}: missing Animation{}", input.clip))?;
            let clip = clips
                .get(handle)
                .ok_or_else(|| format!("state {i}: Animation{} unavailable", input.clip))?;
            let length = clip.duration();
            if !length.is_finite() || length < 0. {
                return Err(format!("state {i}: invalid clip duration"));
            }
            leaves.push((graph.add_clip(handle.clone(), input.weight, blend), length));
            duration = duration.max(f64::from(length));
        }
        // Avoid unbounded traversal of zero/sub-millisecond cycles in one fixed step.
        if duration < 0.001 {
            return Err(format!("state {i}: duration below 1 ms"));
        }
        if state.events.iter().any(|k| {
            !k.time.is_finite()
                || k.time < 0.
                || f64::from(k.time) > duration
                || (k.name.trim().is_empty() && k.sound.is_none())
        }) {
            return Err(format!(
                "state {i}: event has no action or is outside its timeline"
            ));
        }
        let mut keys = state.events.clone();
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        compiled.push(CompiledState {
            leaves,
            duration,
            keys,
            next: state.next,
        });
    }
    Ok((graph, compiled))
}

#[derive(Default)]
struct Cursor {
    state: usize,
    time: f64,
    held: bool,
    entered: bool,
    applied_state: Option<usize>,
}

impl Cursor {
    fn advance(
        &mut self,
        states: &[CompiledState],
        mut dt: f64,
        mut fire: impl FnMut(&TimelineKey),
    ) {
        while !self.held {
            let state = &states[self.state];
            let end = (self.time + dt).min(state.duration);
            let first = if self.entered {
                state
                    .keys
                    .partition_point(|k| f64::from(k.time) <= self.time)
            } else {
                0
            };
            for key in state.keys[first..]
                .iter()
                .take_while(|k| f64::from(k.time) <= end)
            {
                fire(key);
            }
            self.entered = true;
            dt = (dt - (end - self.time)).max(0.);
            self.time = end;
            if end < state.duration {
                break;
            }
            if let Some(next) = state.next {
                self.state = next;
                self.time = 0.;
                self.entered = false;
            } else {
                self.held = true;
            }
        }
    }
}

#[derive(Component)]
enum Playback {
    Idle {
        requested: Option<usize>,
    },
    Loading {
        handle: Handle<Gltf>,
        requested: Option<usize>,
    },
    Ready {
        graph: Handle<AnimationGraph>,
        states: Vec<CompiledState>,
        cursor: Cursor,
    },
}

impl Default for Playback {
    fn default() -> Self {
        Self::Idle { requested: None }
    }
}

#[derive(Component)]
struct BoundModelPlayer;

pub(crate) fn register(app: &mut App) {
    app.register_type::<ModelAnimation>()
        .add_observer(
            |event: On<Remove<ModelAnimation>>,
             mut models: Query<(&mut Playback, Option<&mut SceneGltfModel>)>| {
                if let Ok((mut playback, model)) = models.get_mut(event.entity) {
                    *playback = Playback::Idle { requested: None };
                    // Reinstantiate the bind pose rather than leaving the last sampled bone transforms.
                    if let Some(mut model) = model {
                        model.set_changed();
                    }
                }
            },
        )
        .add_systems(
            FixedUpdate,
            (request_model, prepare, tick)
                .chain()
                .in_set(ModelAnimationSystems)
                .in_set(EngineFixedSet::Gameplay),
        );
}

type ChangedMachine<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static SceneGltfModel, &'static mut Playback),
    (
        With<ModelAnimation>,
        Or<(Changed<SceneGltfModel>, Changed<ModelAnimation>)>,
    ),
>;

fn request_model(
    mut models: ChangedMachine,
    reg: Option<Res<SharedAssetRegistry>>,
    server: Option<Res<AssetServer>>,
    gltfs: Option<Res<Assets<Gltf>>>,
) {
    for (owner, model, mut playback) in &mut models {
        let pending_request = match &*playback {
            Playback::Idle { requested } | Playback::Loading { requested, .. } => *requested,
            Playback::Ready { .. } => None,
        };
        *playback = Playback::Idle {
            requested: pending_request,
        };
        let (Some(uuid), Some(reg), Some(server), Some(_)) = (model.asset, &reg, &server, &gltfs)
        else {
            continue;
        };
        if let Some(handle) = load_animated_gltf(uuid, reg, server) {
            *playback = Playback::Loading {
                handle,
                requested: pending_request,
            };
        } else {
            tracing::warn!(?owner, %uuid, "model missing or animation import disabled");
        }
    }
}

fn prepare(
    mut models: Query<(Entity, &ModelAnimation, &mut Playback)>,
    gltfs: Option<Res<Assets<Gltf>>>,
    clips: Option<Res<Assets<AnimationClip>>>,
    graphs: Option<ResMut<Assets<AnimationGraph>>>,
    server: Option<Res<AssetServer>>,
) {
    let (Some(gltfs), Some(clips), Some(mut graphs)) = (gltfs, clips, graphs) else {
        return;
    };
    for (owner, desc, mut playback) in &mut models {
        let Playback::Loading { handle, requested } = &*playback else {
            continue;
        };
        let requested_state = *requested;
        let Some(gltf) = gltfs.get(handle) else {
            if let Some(LoadState::Failed(err)) =
                server.as_ref().and_then(|s| s.get_load_state(handle.id()))
            {
                tracing::warn!(?owner, %err, "failed to load animation source");
                *playback = Playback::Idle { requested: None };
            }
            continue;
        };
        if gltf.animations.iter().any(|h| !clips.contains(h.id())) {
            continue;
        }
        *playback = match compile(desc, &gltf.animations, &clips) {
            Ok((graph, states)) => {
                let start_state = requested_state
                    .filter(|&idx| idx < states.len())
                    .unwrap_or(desc.initial);
                Playback::Ready {
                    graph: graphs.add(graph),
                    states,
                    cursor: Cursor {
                        state: start_state,
                        ..Default::default()
                    },
                }
            }
            Err(error) => {
                tracing::warn!(?owner, %error, "invalid model animation graph");
                Playback::Idle { requested: None }
            }
        };
    }
}

type Players<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut AnimationPlayer,
        Option<&'static AnimationGraphHandle>,
        Has<BoundModelPlayer>,
    ),
>;

fn tick(
    mut commands: Commands,
    time: Option<Res<Time<Fixed>>>,
    parents: Query<&ChildOf>,
    roots: Query<&ChildOf, With<HydratedGltfModelRoot>>,
    mut players: Players,
    mut models: Query<&mut Playback, (With<ModelAnimation>, With<SceneGltfModel>)>,
) {
    let Some(time) = time else { return };
    let mut groups = HashMap::<Entity, Vec<Entity>>::new();
    for (entity, mut player, _, bound) in &mut players {
        let owner = parents
            .iter_ancestors(entity)
            .find_map(|e| roots.get(e).ok())
            .map(ChildOf::parent);
        if let Some(owner) = owner
            && matches!(models.get(owner), Ok(Playback::Ready { .. }))
        {
            groups.entry(owner).or_default().push(entity);
        } else if bound {
            player.stop_all();
            commands
                .entity(entity)
                .remove::<(AnimationGraphHandle, BoundModelPlayer)>();
        }
    }
    for (owner, entities) in groups {
        let mut playback = models.get_mut(owner).expect("owner queried above");
        let Playback::Ready {
            graph,
            states,
            cursor,
        } = &mut *playback
        else {
            continue;
        };
        let state_changed = cursor.applied_state.is_some_and(|prev| prev != cursor.state);
        cursor.advance(states, time.timestep().as_secs_f64(), |key| {
            commands.trigger_with(
                ModelAnimationEvent {
                    name: key.name.clone(),
                    sound: key.sound,
                },
                AnimationEventTrigger { target: owner },
            );
        });
        let switched = state_changed || cursor.applied_state != Some(cursor.state);
        for entity in entities {
            let (_, mut player, handle, _) = players.get_mut(entity).expect("player queried above");
            if handle.is_none_or(|h| h.0 != *graph) {
                player.stop_all();
                commands
                    .entity(entity)
                    .insert((AnimationGraphHandle(graph.clone()), BoundModelPlayer));
            } else if switched {
                player.stop_all();
            }
            // Bevy evaluates these poses in PostUpdate but must not advance the editor's fixed clock.
            for &(node, length) in &states[cursor.state].leaves {
                player
                    .play(node)
                    .pause()
                    .set_seek_time((cursor.time as f32).min(length));
            }
        }
        cursor.applied_state = Some(cursor.state);
    }
}
