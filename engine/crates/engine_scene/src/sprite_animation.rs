//! Scene-authored atlas clips and deterministic end-of-clip transitions.

use bevy_app::{App, FixedUpdate};
use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_image::TextureAtlasLayout;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_sprite::Sprite;
use bevy_time::{Fixed, Time};
use engine_core::schedule::EngineFixedSet;
use serde::{Deserialize, Serialize};

use crate::SpriteDesc;

/// A state in a sprite animation. Frames are indices into the sprite's texture atlas.
#[derive(Reflect, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SpriteClip {
    /// Display name in the clip editor.
    pub name: String,
    /// Ordered atlas frames (repeated indices are allowed).
    pub frames: Vec<usize>,
    /// Playback rate in frames per second (`0 < fps <= 240`).
    pub fps: f32,
    /// Next state after the final frame; use this state's index to loop, or None to hold.
    pub next: Option<usize>,
}

/// Editable state machine stored on a sprite, included in scenes, prefabs and PIE snapshots.
#[derive(Component, Reflect, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component, Default)]
#[require(SpritePlayback)]
pub struct SpriteAnimation {
    /// Starting clip. Editing the descriptor restarts the machine.
    pub initial: usize,
    /// Authored clip states.
    pub clips: Vec<SpriteClip>,
}

impl SpriteAnimation {
    /// Returns the index of the authored clip whose [`SpriteClip::name`] matches `state`.
    #[must_use]
    pub fn clip_index(&self, state: &str) -> Option<usize> {
        self.clips.iter().position(|clip| clip.name == state)
    }
}

/// Validates that `entity` carries a [`SpriteAnimation`] containing a clip named `state`.
pub fn validate_sprite_state(world: &World, entity: Entity, state: &str) -> Result<usize, String> {
    let Some(machine) = world.get::<SpriteAnimation>(entity) else {
        return Err(format!("entity {entity:?} has no SpriteAnimation component"));
    };
    machine.clip_index(state).ok_or_else(|| {
        let available: Vec<&str> = machine.clips.iter().map(|c| c.name.as_str()).collect();
        format!(
            "sprite animation state '{state}' not found (available: [{}])",
            available.join(", ")
        )
    })
}

/// Switches `entity`'s active [`SpriteAnimation`] clip to `state` without mutating the authored
/// descriptor, keeping playback smooth when `state` is already active.
pub fn play_sprite_state(world: &mut World, entity: Entity, state: &str) -> Result<(), String> {
    let target = validate_sprite_state(world, entity, state)?;
    if let Some(mut playback) = world.get_mut::<SpritePlayback>(entity) {
        let current = playback.requested.unwrap_or(playback.clip);
        if playback.initialized && current == target {
            return Ok(());
        }
        playback.clip = target;
        playback.seconds = 0.0;
        playback.initialized = true;
        playback.requested = Some(target);
    } else if world.get_entity(entity).is_ok() {
        world.entity_mut(entity).insert(SpritePlayback {
            clip: target,
            seconds: 0.0,
            initialized: true,
            requested: Some(target),
        });
    }
    Ok(())
}

/// Returns the name of the currently active [`SpriteAnimation`] clip on `entity`, if any.
#[must_use]
pub fn current_sprite_state(world: &World, entity: Entity) -> Option<String> {
    let machine = world.get::<SpriteAnimation>(entity)?;
    let idx = world
        .get::<SpritePlayback>(entity)
        .filter(|p| p.initialized || p.requested.is_some())
        .map_or(machine.initial, |p| p.requested.unwrap_or(p.clip));
    machine.clips.get(idx).map(|clip| clip.name.clone())
}

/// Transient playback cursor. Never serialized into a scene.
#[derive(Component, Default)]
struct SpritePlayback {
    clip: usize,
    seconds: f64,
    initialized: bool,
    requested: Option<usize>,
}

/// Fixed gameplay tick for sprite clips; the editor gates this set during edit/pause.
#[derive(SystemSet, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpriteAnimationSystems;

impl SpritePlayback {
    fn advance(&mut self, machine: &SpriteAnimation, dt: f64) -> Option<usize> {
        self.seconds += dt;
        loop {
            let clip = machine.clips.get(self.clip)?;
            if clip.frames.is_empty()
                || !clip.fps.is_finite()
                || clip.fps <= 0.0
                || clip.fps > 240.0
            {
                return None;
            }
            let fps = f64::from(clip.fps);
            let duration = clip.frames.len() as f64 / fps;
            if self.seconds < duration {
                return clip
                    .frames
                    .get(((self.seconds * fps) as usize).min(clip.frames.len() - 1))
                    .copied();
            }
            let Some(next) = clip.next else {
                self.seconds = duration;
                return clip.frames.last().copied();
            };
            if next == self.clip {
                self.seconds %= duration;
            } else {
                self.seconds -= duration;
            }
            self.clip = next;
        }
    }
}

pub(crate) fn register(app: &mut App) {
    app.register_type::<SpriteAnimation>()
        .register_type::<SpriteClip>()
        .add_observer(
            |event: On<Remove<SpriteAnimation>>, mut sprites: Query<&mut SpriteDesc>| {
                if let Ok(mut desc) = sprites.get_mut(event.entity) {
                    desc.set_changed();
                }
            },
        )
        .add_systems(
            FixedUpdate,
            tick.in_set(SpriteAnimationSystems)
                .in_set(EngineFixedSet::Gameplay),
        );
}

fn tick(
    time: Option<Res<Time<Fixed>>>,
    layouts: Option<Res<Assets<TextureAtlasLayout>>>,
    mut sprites: Query<(
        Ref<SpriteAnimation>,
        &mut SpritePlayback,
        Option<&mut Sprite>,
    )>,
) {
    for (machine, mut cursor, sprite) in &mut sprites {
        // Descriptors can be loaded a fixed tick before hydration inserts the live sprite.
        if let Some(requested) = cursor.requested.take() {
            cursor.clip = requested;
            cursor.seconds = 0.;
            cursor.initialized = true;
        } else if machine.is_changed() || !cursor.initialized {
            *cursor = SpritePlayback {
                clip: machine.initial,
                seconds: 0.,
                initialized: true,
                requested: None,
            };
        }
        let (Some(time), Some(layouts), Some(mut sprite)) = (&time, &layouts, sprite) else {
            continue;
        };
        let Some(atlas) = &sprite.texture_atlas else {
            continue;
        };
        let Some(layout) = layouts.get(&atlas.layout) else {
            continue;
        };
        if let Some(index) = cursor.advance(&machine, time.timestep().as_secs_f64())
            && index < layout.len()
            && index != atlas.index
        {
            sprite.texture_atlas.as_mut().unwrap().index = index;
        }
    }
}
