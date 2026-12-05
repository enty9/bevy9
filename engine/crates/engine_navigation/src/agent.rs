//! Fixed-tick navigation for agents parented directly to a navigation surface.

use bevy_asset::Assets;
use bevy_ecs::prelude::*;
use bevy_math::Vec3;
use bevy_reflect::{std_traits::ReflectDefault, Reflect};
use bevy_time::{Fixed, Time};
use bevy_transform::components::Transform;

use crate::{mesh::Leg, NavMesh, NavSurface};

/// A kinematic point agent. All quantities are in the parent surface's local space.
#[derive(Component, Reflect, Clone, Debug)]
#[reflect(Component, Default)]
#[require(Transform, NavAgentState)]
pub struct NavAgent {
    /// Local-space destination; `None` parks the agent.
    pub goal: Option<Vec3>,
    /// Maximum distance per simulation second.
    pub speed: f32,
    /// Personal space used for local crowd avoidance (not obstacle erosion).
    pub radius: f32,
    /// Maximum distance above/below the surface for start and goal projection.
    pub snap_height: f32,
}

impl Default for NavAgent {
    fn default() -> Self {
        Self {
            goal: None,
            speed: 2.,
            radius: 0.3,
            snap_height: 1.,
        }
    }
}

/// Current motion result available to gameplay and the PIE debugger.
#[derive(Reflect, Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum MotionStatus {
    /// No active move request.
    #[default]
    Idle,
    /// The parent or its navigation asset is unavailable.
    WaitingForSurface,
    /// Following a walkable corridor.
    Moving,
    /// No safe forward or lateral step this tick; retrying.
    Yielding,
    /// The projected destination was reached.
    Arrived,
    /// Invalid settings, invalid endpoints or no connected route.
    Unreachable,
}

#[derive(Default, Debug)]
struct Route {
    key: Option<(Entity, u64, Vec3, f32, f32)>,
    last_position: Option<Vec3>,
    legs: Vec<Leg>, // reversed, next leg last
}

/// Transient execution state; not included in scene or PIE snapshots.
#[derive(Component, Reflect, Default, Debug)]
#[reflect(Component)]
pub struct NavAgentState {
    /// Last fixed-tick motion result.
    pub status: MotionStatus,
    /// Goal evaluated by the last motion tick.
    pub goal: Option<Vec3>,
    /// Local velocity used by neighboring agents.
    pub velocity: Vec3,
    #[reflect(ignore)]
    route: Route,
}

#[derive(Clone, Copy)]
struct Neighbor {
    entity: Entity,
    surface: Entity,
    pos: Vec3,
    radius: f32,
    velocity: Vec3,
    // The chosen displacement of an earlier agent, or zero for an undecided one.
    step: Vec3,
}

/// Squared distance at closest approach over a simultaneous linear sweep.
fn clearance(offset: Vec3, relative_step: Vec3) -> f32 {
    let t = if relative_step.length_squared() > 0. {
        (-offset.dot(relative_step) / relative_step.length_squared()).clamp(0., 1.)
    } else {
        0.
    };
    (offset + t * relative_step).length_squared()
}

fn choose_step(
    mesh: &NavMesh,
    leg: Leg,
    me: Neighbor,
    neighbors: &[Neighbor],
    speed: f32,
    dt: f32,
) -> Vec3 {
    let to = leg.end - me.pos;
    let distance = to.length();
    let forward = to.normalize_or_zero();
    let side = forward
        .cross(mesh.face_normal(leg.face))
        .normalize_or_zero();
    let length = distance.min(speed * dt);
    // The agent brakes at this waypoint. Predicting a velocity beyond the end
    // can make it orbit a reachable goal near a parked neighbor indefinitely.
    let horizon = (3. * me.radius / speed)
        .clamp(dt.min(1.), 1.)
        .min(distance / speed);
    let mut best = Vec3::ZERO;
    let mut best_score = f32::INFINITY;
    for angle in [0_f32, 30., -30., 60., -60., 90., -90.] {
        let (sin, cos) = bevy_math::ops::sin_cos(angle.to_radians());
        let delta = if angle == 0. && length == distance {
            to
        } else {
            (forward * cos + side * sin) * length
        };
        if angle != 0. && !mesh.inside_face(leg.face, me.pos + delta) {
            continue;
        }
        let mut penalty: f32 = 0.;
        for n in neighbors
            .iter()
            .filter(|n| n.entity != me.entity && n.surface == me.surface)
        {
            let r = me.radius + n.radius;
            if r <= 0. {
                continue;
            }
            let offset = me.pos - n.pos;
            // Do not create a new overlap or deepen an existing overlap. Testing
            // the swept segment also prevents two fast agents from trading places.
            if clearance(offset, delta - n.step) + 1e-6 * r * r
                < (r * r).min(offset.length_squared())
            {
                penalty = f32::INFINITY;
                break;
            }
            let predicted = clearance(offset, (delta / dt - n.velocity) * horizon).sqrt();
            penalty = penalty.max((1. - predicted / (1.4 * r)).max(0.));
        }
        if angle == 0. && length == distance && penalty.is_finite() {
            return delta;
        }
        let score = (1. - cos) + 3. * penalty;
        if score < best_score {
            best_score = score;
            best = delta;
            if score == 0. {
                break;
            }
        }
    }
    best
}

pub(crate) fn move_agents(
    time: Res<Time<Fixed>>,
    meshes: Res<Assets<NavMesh>>,
    surfaces: Query<&NavSurface>,
    trees: Query<&crate::BehaviorTrace, With<crate::BehaviorTree>>,
    mut agents: Query<(
        Entity,
        Option<&ChildOf>,
        &NavAgent,
        &mut Transform,
        &mut NavAgentState,
    )>,
) {
    let dt = time.timestep().as_secs_f32();
    let mut crowd: Vec<_> = agents
        .iter()
        .filter_map(|(entity, parent, a, t, s)| {
            Some(Neighbor {
                entity,
                surface: parent?.parent(),
                pos: t.translation,
                radius: a.radius.max(0.),
                velocity: s.velocity,
                step: Vec3::ZERO,
            })
        })
        .collect();
    crowd.sort_unstable_by_key(|n| (n.surface, n.entity));
    // Keep parentless agents observable rather than leaving a stale Arrived result.
    for (_, parent, _, _, mut state) in &mut agents {
        if parent.is_none() {
            *state = NavAgentState {
                status: MotionStatus::WaitingForSurface,
                ..Default::default()
            };
        }
    }
    for group in crowd.chunk_by_mut(|a, b| a.surface == b.surface) {
        let mesh = surfaces
            .get(group[0].surface)
            .ok()
            .and_then(|s| s.mesh(&meshes));
        for i in 0..group.len() {
            let mut me = group[i];
            let (_, _, agent, mut transform, mut state) = agents.get_mut(me.entity).unwrap();
            let goal = trees
                .get(me.entity)
                .map_or(agent.goal, |trace| trace.intent);
            state.goal = goal;
            state.velocity = Vec3::ZERO;
            let Some(goal) = goal else {
                state.route = Route::default();
                state.status = MotionStatus::Idle;
                continue;
            };
            let Some(mesh) = mesh else {
                state.route = Route::default();
                state.status = MotionStatus::WaitingForSurface;
                continue;
            };
            if !agent.radius.is_finite()
                || agent.radius < 0.
                || !agent.speed.is_finite()
                || agent.speed <= 0.
            {
                state.status = MotionStatus::Unreachable;
                state.route = Route::default();
                continue;
            }
            let key = (
                me.surface,
                mesh.revision,
                goal,
                agent.snap_height,
                agent.radius,
            );
            if state.route.key != Some(key) || state.route.last_position != Some(me.pos) {
                state.route = Route {
                    key: Some(key),
                    last_position: Some(me.pos),
                    legs: Vec::new(),
                };
                let Some((origin, mut legs)) =
                    mesh.corridor(me.pos, goal, agent.snap_height, agent.radius)
                else {
                    state.status = MotionStatus::Unreachable;
                    continue;
                };
                legs.reverse();
                state.route.legs = legs;
                me.pos = origin;
                transform.translation = origin;
                state.route.last_position = Some(origin);
            }
            let Some(&leg) = state.route.legs.last() else {
                continue;
            };
            let delta = choose_step(mesh, leg, me, group, agent.speed, dt);
            let arrived = delta == leg.end - me.pos;
            transform.translation = if arrived { leg.end } else { me.pos + delta };
            if arrived {
                state.route.legs.pop();
            }
            state.status = if state.route.legs.is_empty() {
                MotionStatus::Arrived
            } else if delta == Vec3::ZERO && !arrived {
                MotionStatus::Yielding
            } else {
                MotionStatus::Moving
            };
            state.route.last_position = Some(transform.translation);
            state.velocity = delta / dt;
            group[i].step = transform.translation - group[i].pos;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_app::{App, FixedUpdate};
    use bevy_math::Vec2;

    #[test]
    fn opposite_agents_pass_without_overlapping_in_xy_and_on_a_ramp() {
        for xy in [true, false] {
            let p = |x: f32, y: f32| {
                if xy {
                    Vec3::new(x, y, 0.)
                } else {
                    Vec3::new(x, 0.2 * x, y)
                }
            };
            let corners = [(-5., -4.), (-5., 4.), (5., 4.), (5., -4.)];
            let indices = [[0, 1, 2], [0, 2, 3]];
            let mesh = if xy {
                NavMesh::from_polygons(&corners.map(|(x, y)| Vec2::new(x, y)), &indices)
            } else {
                NavMesh::from_geometry(corners.map(|(x, y)| p(x, y)).to_vec(), &indices, 45.)
            }
            .unwrap();
            let mut app = App::new();
            app.init_resource::<Assets<NavMesh>>()
                .init_resource::<Time<Fixed>>()
                .add_systems(FixedUpdate, move_agents);
            let h = app.world_mut().resource_mut::<Assets<NavMesh>>().add(mesh);
            let surface = app
                .world_mut()
                .spawn(NavSurface {
                    handle: Some(h),
                    ..Default::default()
                })
                .id();
            let mut spawn = |x| {
                app.world_mut()
                    .spawn((
                        ChildOf(surface),
                        Transform::from_translation(p(x, 0.)),
                        NavAgent {
                            goal: Some(p(-x, 0.)),
                            ..Default::default()
                        },
                    ))
                    .id()
            };
            let (a, b) = (spawn(-3.), spawn(3.));
            for _ in 0..400 {
                app.world_mut().run_schedule(FixedUpdate);
                let point = |e| app.world().get::<Transform>(e).unwrap().translation;
                assert!(point(a).distance(point(b)) >= 0.5999);
                if !xy {
                    assert!((point(a).y - 0.2 * point(a).x).abs() < 0.0001);
                }
            }
            for (e, x) in [(a, 3.), (b, -3.)] {
                assert_eq!(
                    app.world().get::<NavAgentState>(e).unwrap().status,
                    MotionStatus::Arrived
                );
                assert!(
                    app.world()
                        .get::<Transform>(e)
                        .unwrap()
                        .translation
                        .distance(p(x, 0.))
                        < 1e-4
                );
            }
            app.world_mut().get_mut::<NavAgent>(a).unwrap().goal = Some(p(8., 0.));
            app.world_mut().run_schedule(FixedUpdate);
            assert_eq!(
                app.world().get::<NavAgentState>(a).unwrap().status,
                MotionStatus::Unreachable
            );
        }
    }
}
