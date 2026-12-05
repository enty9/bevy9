//! Memory sequences and selectors compiled to fixed-tick move/wait instructions.

use std::{
    io,
    sync::atomic::{AtomicU64, Ordering},
};

use bevy_asset::{
    io::Reader, Asset, AssetLoader, AssetServer, Assets, Handle, LoadContext, LoadState,
};
use bevy_ecs::prelude::*;
use bevy_math::Vec3;
use bevy_reflect::{std_traits::ReflectDefault, Reflect, TypePath};
use bevy_time::{Fixed, Time};
use engine_core::AssetUuid;
use serde::Deserialize;

use crate::{MotionStatus, NavAgent, NavAgentState};

/// Authored binding to a `.btree.ron`. With a tree attached the tree supplies the
/// movement goal; removing it returns control to the agent's authored goal.
#[derive(Component, Default, Reflect, Debug)]
#[reflect(Component, Default)]
#[require(NavAgent, BehaviorTrace)]
pub struct BehaviorTree {
    /// Behavior asset UUID in the project registry.
    pub asset: Option<AssetUuid>,
    /// Restart at the root on the tick following a terminal result.
    pub repeat: bool,
    #[reflect(ignore)]
    handle: Option<Handle<Program>>,
}

/// Tree outcome at the last simulation tick.
#[derive(Reflect, Copy, Clone, PartialEq, Eq, Debug, Default)]
pub enum TreeStatus {
    /// Waiting for an assigned asset to load.
    #[default]
    WaitingForAsset,
    /// The assigned asset could not be read or compiled.
    LoadFailed,
    /// A leaf is executing.
    Running,
    /// Root completed successfully.
    Success,
    /// Root exhausted its alternatives.
    Failure,
}

/// Read-only PIE diagnostics and transient interpreter state. Never scene-serialized.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
pub struct BehaviorTrace {
    /// Root-to-leaf path of the last instruction evaluated (includes child indices).
    pub active_node: String,
    /// Current execution status.
    pub status: TreeStatus,
    /// Time spent in the current wait instruction.
    pub elapsed: f32,
    #[reflect(ignore)]
    pub(crate) intent: Option<Vec3>,
    #[reflect(ignore)]
    revision: u64,
    #[reflect(ignore)]
    pc: usize,
}

#[derive(Deserialize)]
struct Document {
    schema_version: u32,
    root: Node,
}

#[derive(Deserialize)]
enum Node {
    Sequence(Vec<Node>),
    Selector(Vec<Node>),
    MoveTo(Vec3),
    Wait(f32),
}

#[derive(Clone, Copy)]
enum Action {
    Move(Vec3),
    Wait(f32),
}
#[derive(Clone, Copy)]
enum Next {
    Leaf(usize),
    Done(bool),
}
struct Instruction {
    path: String,
    action: Action,
    success: Next,
    failure: Next,
}

#[derive(Asset, TypePath)]
pub(crate) struct Program {
    code: Vec<Instruction>,
    entry: usize,
    revision: u64,
}

impl Program {
    fn parse(bytes: &[u8]) -> io::Result<Self> {
        let doc: Document = ron::de::from_bytes(bytes).map_err(io::Error::other)?;
        if doc.schema_version != 1 {
            return Err(io::Error::other("unsupported .btree.ron version"));
        }
        let mut code = Vec::new();
        let entry = compile(
            doc.root,
            "",
            0,
            Next::Done(true),
            Next::Done(false),
            &mut code,
        )?;
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Ok(Self {
            code,
            entry,
            revision: NEXT.fetch_add(1, Ordering::Relaxed),
        })
    }
}

// Reverse compilation threads each child's result to its continuation. Runtime
// cost is one leaf per tick, independent of nesting; no recursion or busy loops.
fn compile(
    node: Node,
    path: &str,
    depth: usize,
    success: Next,
    failure: Next,
    code: &mut Vec<Instruction>,
) -> io::Result<usize> {
    if depth > 32 || code.len() >= 4096 {
        return Err(io::Error::other(
            "behavior tree exceeds depth or leaf budget",
        ));
    }
    let sequence = matches!(node, Node::Sequence(_));
    let (label, action) = match node {
        Node::Sequence(children) | Node::Selector(children) => {
            let label = if sequence { "Sequence" } else { "Selector" };
            let mut first = None;
            for (i, child) in children.into_iter().enumerate().rev() {
                let (s, f) = if sequence {
                    (first.map_or(success, Next::Leaf), failure)
                } else {
                    (success, first.map_or(failure, Next::Leaf))
                };
                first = Some(compile(
                    child,
                    &format!("{path}{label}[{i}] / "),
                    depth + 1,
                    s,
                    f,
                    code,
                )?);
            }
            return first.ok_or_else(|| io::Error::other(format!("empty {label} at {path}")));
        }
        Node::MoveTo(p) if p.is_finite() => ("MoveTo", Action::Move(p)),
        Node::Wait(t) if t.is_finite() && t >= 0. => ("Wait", Action::Wait(t)),
        _ => return Err(io::Error::other(format!("invalid action at {path}"))),
    };
    let index = code.len();
    code.push(Instruction {
        path: format!("{path}{label}"),
        action,
        success,
        failure,
    });
    Ok(index)
}

#[derive(Default, TypePath)]
pub(crate) struct TreeLoader;
impl AssetLoader for TreeLoader {
    type Asset = Program;
    type Settings = ();
    type Error = io::Error;
    async fn load(
        &self,
        reader: &mut dyn Reader,
        _: &(),
        _: &mut LoadContext<'_>,
    ) -> io::Result<Program> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Program::parse(&bytes)
    }
    fn extensions(&self) -> &[&str] {
        &["btree.ron"]
    }
}

pub(crate) fn bind_trees(
    server: Res<AssetServer>,
    mut trees: Query<(&mut BehaviorTree, &mut BehaviorTrace), Changed<BehaviorTree>>,
) {
    for (mut tree, mut trace) in &mut trees {
        tree.bypass_change_detection().handle = tree
            .asset
            .map(|id| server.load(format!("uuid://{id}.btree.ron")));
        *trace = BehaviorTrace::default();
    }
}

pub(crate) fn tick_trees(
    time: Res<Time<Fixed>>,
    server: Res<AssetServer>,
    programs: Res<Assets<Program>>,
    mut trees: Query<(&BehaviorTree, &NavAgentState, &mut BehaviorTrace)>,
) {
    for (tree, motion, mut trace) in &mut trees {
        let Some(program) = tree.handle.as_ref().and_then(|h| programs.get(h)) else {
            *trace = BehaviorTrace::default();
            if tree
                .handle
                .as_ref()
                .is_some_and(|h| matches!(server.load_state(h.id()), LoadState::Failed(_)))
            {
                trace.status = TreeStatus::LoadFailed;
            }
            continue;
        };
        if trace.revision != program.revision {
            *trace = BehaviorTrace {
                revision: program.revision,
                pc: program.entry,
                ..Default::default()
            };
        } else if matches!(trace.status, TreeStatus::Success | TreeStatus::Failure) {
            if !tree.repeat {
                continue;
            }
            trace.pc = program.entry;
        }
        let ins = &program.code[trace.pc];
        trace.active_node.clone_from(&ins.path);
        trace.status = TreeStatus::Running;
        let result = match ins.action {
            Action::Wait(duration) => {
                trace.intent = None;
                trace.elapsed += time.timestep().as_secs_f32();
                (trace.elapsed >= duration).then_some(true)
            }
            Action::Move(goal) => {
                // Consume only feedback to this leaf's request, never a previous
                // MoveTo or a goal authored on the agent before the tree started.
                let requested = trace.intent == Some(goal) && motion.goal == Some(goal);
                trace.intent = Some(goal);
                match (requested, motion.status) {
                    (true, MotionStatus::Arrived) => Some(true),
                    (true, MotionStatus::Unreachable) => Some(false),
                    _ => None,
                }
            }
        };
        if let Some(ok) = result {
            trace.elapsed = 0.;
            trace.intent = None;
            match if ok { ins.success } else { ins.failure } {
                Next::Leaf(pc) => trace.pc = pc,
                Next::Done(ok) => {
                    trace.status = if ok {
                        TreeStatus::Success
                    } else {
                        TreeStatus::Failure
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_empty_composites_bad_versions_and_negative_waits() {
        for doc in [
            "(schema_version:2,root:Wait(0.))",
            "(schema_version:1,root:Sequence([]))",
            "(schema_version:1,root:Selector([Wait(-1.)]))",
        ] {
            assert!(Program::parse(doc.as_bytes()).is_err());
        }
    }
}
