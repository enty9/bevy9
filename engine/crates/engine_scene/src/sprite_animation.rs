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

/// Transient playback cursor. Never serialized into a scene.
#[derive(Component, Default)]
struct SpritePlayback {
    clip: usize,
    seconds: f64,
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
        if machine.is_changed() {
            *cursor = SpritePlayback {
                clip: machine.initial,
                seconds: 0.,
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
