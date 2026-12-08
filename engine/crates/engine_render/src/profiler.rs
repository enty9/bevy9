//! On-demand CPU timing, tracked draw submissions, and asset memory sampling for the editor.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use bevy_app::{App, First, Last, MainScheduleOrder, Plugin};
use bevy_asset::Assets;
use bevy_diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy_ecs::{
    entity::Entities,
    resource::Resource,
    schedule::{IntoScheduleConfigs, ScheduleLabel},
    system::{Local, Res},
};
use bevy_image::Image;
use bevy_log::{BoxedLayer, LogPlugin, DEFAULT_FILTER};
use bevy_render::{mesh::allocator::MeshAllocator, Render, RenderApp, RenderSystems};
use serde::Serialize;
use tracing::{
    field::{Field, Visit},
    span::{Attributes, Id},
    subscriber::Interest,
    Event, Metadata,
};
use tracing_subscriber::{
    filter::filter_fn,
    layer::{Context, Filter},
    registry::LookupSpan,
    Layer,
};

const LEASE: Duration = Duration::from_secs(2);
const MAX_SYSTEMS: usize = 2048;
const DRAW_TARGET: &str = "bevy_render::render_phase::draw_state";

/// Installs the editor profiler. Captures expire when the panel stops polling.
pub struct ProfilerPlugin;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ScheduleLabel)]
struct MainStart;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ScheduleLabel)]
struct MainEnd;

impl Plugin for ProfilerPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ProfilerCapture>()
            .init_resource::<FrameStart>()
            .init_resource::<DiagnosticsStore>()
            .add_plugins(FrameTimeDiagnosticsPlugin::default())
            .add_systems(MainStart, begin_main)
            .add_systems(MainEnd, finish_main);
        let mut order = app.world_mut().resource_mut::<MainScheduleOrder>();
        order.insert_before(First, MainStart);
        order.insert_after(Last, MainEnd);
        let capture = app.world().resource::<ProfilerCapture>().clone();
        let render_app = app.get_sub_app_mut(RenderApp);
        if let Some(render_app) = render_app {
            render_app
                .insert_resource(capture)
                .init_resource::<FrameStart>()
                .add_systems(
                    Render,
                    (
                        begin_render.before(RenderSystems::ExtractCommands),
                        finish_render.after(RenderSystems::PostCleanup),
                    ),
                );
        }
    }
}

/// Rolling editor capture shared with the render world and the tracing subscriber.
#[derive(Clone, Default, Resource)]
pub struct ProfilerCapture(Arc<Capture>);

#[derive(Default)]
struct Capture {
    active: AtomicBool,
    traced: AtomicBool,
    draw_calls: AtomicU32,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    until: Option<Instant>,
    latest: FrameSample,
    systems: HashMap<Arc<str>, SystemStats>,
}

/// Most recent frame and a bounded list of systems sampled since the last poll.
#[derive(Default, Debug, Serialize)]
pub struct ProfileSample {
    /// Latest main/render data; unavailable sources serialize as `null`.
    pub frame: FrameSample,
    /// Longest-running (inclusive) ECS system spans, sorted by accumulated time.
    pub systems: Vec<SystemSample>,
    /// Whether a profiling tracing layer is installed in this process.
    pub system_tracing: bool,
}

/// Measured frame timings and resident asset counters.
#[derive(Default, Debug, Clone, Serialize)]
pub struct FrameSample {
    /// Monotonic counter for sampled main frames.
    pub sequence: u32,
    /// Frame interval from Bevy diagnostics, including pacing.
    pub frame_interval_ms: Option<f64>,
    /// CPU elapsed time through the main schedules (ms).
    pub main_cpu_ms: Option<f64>,
    /// CPU elapsed time through the render schedule (ms).
    pub render_cpu_ms: Option<f64>,
    /// Calls submitted through Bevy's tracked pass, counting a multi-draw as one submission.
    pub tracked_draw_calls: Option<u32>,
    /// Total live ECS entities in the main world.
    pub entities: u32,
    /// Source image pixel bytes resident in the main world (sampled periodically).
    pub image_cpu_bytes: u64,
    /// GPU buffer bytes reserved by the mesh slab allocator.
    pub mesh_gpu_bytes: Option<u64>,
}

#[derive(Default)]
struct SystemStats {
    total: Duration,
    peak: Duration,
    runs: u32,
}

/// Aggregate for calls to one system in a polling interval.
#[derive(Debug, Serialize)]
pub struct SystemSample {
    name: String,
    total_ms: f64,
    max_ms: f64,
    runs: u32,
}

impl ProfilerCapture {
    /// Renew the profiling lease and drain the system aggregates, preserving the latest frame.
    pub fn sample(&self) -> ProfileSample {
        let mut state = self.0.state.lock().unwrap();
        let now = Instant::now();
        if state.until.is_none_or(|until| until <= now) {
            state.latest = FrameSample::default();
            state.systems.clear();
        }
        state.until = Some(now + LEASE);
        let was_active = self.0.active.swap(true, Relaxed);
        let frame = state.latest.clone();
        let measured = core::mem::take(&mut state.systems);
        drop(state);
        if !was_active {
            tracing::callsite::rebuild_interest_cache();
        }
        let mut measured: Vec<_> = measured.into_iter().collect();
        measured.sort_unstable_by(|a, b| b.1.total.cmp(&a.1.total).then_with(|| a.0.cmp(&b.0)));
        ProfileSample {
            frame,
            systems: measured
                .into_iter()
                .take(32)
                .map(|(name, stat)| SystemSample {
                    name: name.to_string(),
                    total_ms: ms(stat.total),
                    max_ms: ms(stat.peak),
                    runs: stat.runs,
                })
                .collect(),
            system_tracing: self.0.traced.load(Relaxed),
        }
    }
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

fn begin_main(capture: Res<ProfilerCapture>, clock: Res<FrameStart>) {
    if capture.0.active.load(Relaxed) {
        let mut state = capture.0.state.lock().unwrap();
        let now = Instant::now();
        if state.until.is_some_and(|until| now < until) {
            *clock.0.lock().unwrap() = Some(now);
            return;
        }
        let was_active = capture.0.active.swap(false, Relaxed);
        *state = State::default();
        drop(state);
        STARTS.with_borrow_mut(Vec::clear);
        if was_active {
            tracing::callsite::rebuild_interest_cache();
        }
    }
}

// Non-exclusive scheduled systems can't share `Local` state. Use a resource-level
// clock for the main frame; the render side has its own clock in the render world.
#[derive(Resource, Default)]
struct FrameStart(Mutex<Option<Instant>>);

fn finish_main(
    capture: Res<ProfilerCapture>,
    clock: Res<FrameStart>,
    diagnostics: Res<DiagnosticsStore>,
    entities: &Entities,
    images: Option<Res<Assets<Image>>>,
    mut last_memory: Local<Option<Instant>>,
) {
    let Some(start) = clock.0.lock().unwrap().take() else {
        return;
    };
    let now = Instant::now();
    let mut state = capture.0.state.lock().unwrap();
    state.latest.main_cpu_ms = Some(ms(now - start));
    state.latest.sequence = state.latest.sequence.wrapping_add(1);
    state.latest.frame_interval_ms = diagnostics
        .get(&FrameTimeDiagnosticsPlugin::FRAME_TIME)
        .and_then(|d| d.value());
    state.latest.entities = entities.len();
    if state.latest.sequence == 1
        || last_memory.is_none_or(|last| now - last >= Duration::from_millis(500))
    {
        state.latest.image_cpu_bytes = images
            .iter()
            .flat_map(|images| images.iter())
            .filter_map(|(_, image)| image.data.as_ref())
            .map(|data| data.len() as u64)
            .sum();
        *last_memory = Some(now);
    }
}

fn begin_render(capture: Res<ProfilerCapture>, clock: Res<FrameStart>) {
    if capture.0.active.load(Relaxed) {
        capture.0.draw_calls.store(0, Relaxed);
        *clock.0.lock().unwrap() = Some(Instant::now());
    }
}

fn finish_render(
    capture: Res<ProfilerCapture>,
    clock: Res<FrameStart>,
    allocator: Option<Res<MeshAllocator>>,
) {
    let Some(start) = clock.0.lock().unwrap().take() else {
        return;
    };
    let mut state = capture.0.state.lock().unwrap();
    state.latest.render_cpu_ms = Some(ms(start.elapsed()));
    state.latest.tracked_draw_calls = capture
        .0
        .traced
        .load(Relaxed)
        .then(|| capture.0.draw_calls.load(Relaxed));
    state.latest.mesh_gpu_bytes = allocator.map(|allocator| allocator.slabs_size());
}

/// Configures Bevy logging with the editor tracing layer. Tracked draw traces are kept out of the console.
pub fn log_plugin() -> LogPlugin {
    LogPlugin {
        filter: format!("{DEFAULT_FILTER}{DRAW_TARGET}=trace"),
        custom_layer: |app| {
            let capture = app
                .world_mut()
                .get_resource_or_init::<ProfilerCapture>()
                .clone();
            capture.0.traced.store(true, Relaxed);
            Some(Box::new(
                DrawTraceGate(capture.clone())
                    .and_then(ProfileLayer(capture.clone()).with_filter(ProfileFilter(capture))),
            ) as BoxedLayer)
        },
        fmt_layer: |_| {
            Some(Box::new(
                tracing_subscriber::fmt::layer()
                    .with_writer(std::io::stderr)
                    .with_filter(filter_fn(|meta| !is_draw_trace(meta))),
            ))
        },
        ..Default::default()
    }
}

fn is_system(meta: &Metadata<'_>) -> bool {
    meta.is_span() && meta.name() == "system" && meta.target().starts_with("bevy_ecs::system::")
}

fn is_draw_trace(meta: &Metadata<'_>) -> bool {
    !meta.is_span() && meta.target() == DRAW_TARGET && *meta.level() == tracing::Level::TRACE
}

struct DrawTraceGate(ProfilerCapture);

impl<S: tracing::Subscriber> Layer<S> for DrawTraceGate {
    fn register_callsite(&self, meta: &'static Metadata<'static>) -> Interest {
        if is_draw_trace(meta) && !self.0 .0.active.load(Relaxed) {
            Interest::never()
        } else {
            Interest::always()
        }
    }

    fn enabled(&self, meta: &Metadata<'_>, _: Context<'_, S>) -> bool {
        !is_draw_trace(meta) || self.0 .0.active.load(Relaxed)
    }
}

struct ProfileFilter(ProfilerCapture);

impl<S> Filter<S> for ProfileFilter {
    fn enabled(&self, meta: &Metadata<'_>, _: &Context<'_, S>) -> bool {
        is_system(meta) || (is_draw_trace(meta) && self.0 .0.active.load(Relaxed))
    }

    fn callsite_enabled(&self, meta: &'static Metadata<'static>) -> Interest {
        if is_system(meta) {
            Interest::always()
        } else if is_draw_trace(meta) {
            if self.0 .0.active.load(Relaxed) {
                Interest::always()
            } else {
                Interest::never()
            }
        } else {
            Interest::never()
        }
    }
}

struct ProfileLayer(ProfilerCapture);

thread_local! {
    static STARTS: RefCell<Vec<(Id, Instant)>> = const { RefCell::new(Vec::new()) };
}

struct Name(Arc<str>);

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> Layer<S> for ProfileLayer {
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let mut field = StringField("name", String::new());
            attrs.record(&mut field);
            if !field.1.is_empty() {
                span.extensions_mut().insert(Name(field.1.into()));
            }
        }
    }

    fn on_enter(&self, id: &Id, _: Context<'_, S>) {
        if self.0 .0.active.load(Relaxed) {
            STARTS.with_borrow_mut(|stack| stack.push((id.clone(), Instant::now())));
        }
    }

    fn on_exit(&self, id: &Id, ctx: Context<'_, S>) {
        if !self.0 .0.active.load(Relaxed) {
            return;
        }
        let start = STARTS.with_borrow_mut(|stack| {
            if stack.last().is_some_and(|(active, _)| active == id) {
                stack.pop()
            } else {
                None
            }
        });
        let (Some((_, start)), Some(span)) = (start, ctx.span(id)) else {
            return;
        };
        let extensions = span.extensions();
        let Some(Name(name)) = extensions.get::<Name>() else {
            return;
        };
        let time = start.elapsed();
        let mut state = self.0 .0.state.lock().unwrap();
        if state.systems.len() < MAX_SYSTEMS || state.systems.contains_key(name) {
            let stats = state.systems.entry(name.clone()).or_default();
            stats.runs += 1;
            stats.total += time;
            stats.peak = stats.peak.max(time);
        }
    }

    fn on_event(&self, event: &Event<'_>, _: Context<'_, S>) {
        if self.0 .0.active.load(Relaxed) {
            let mut visitor = DrawMessage(false);
            event.record(&mut visitor);
            if visitor.0 {
                self.0 .0.draw_calls.fetch_add(1, Relaxed);
            }
        }
    }
}

struct StringField(&'static str, String);
impl Visit for StringField {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == self.0 {
            value.clone_into(&mut self.1);
        }
    }
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == self.0 {
            self.1 = format!("{value:?}");
        }
    }
}

struct DrawMessage(bool);
impl Visit for DrawMessage {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        if field.name() == "message" {
            // Only inspect the start of the formatter, without allocating or formatting handles.
            struct Prefix<'a>(&'a mut bool);
            impl fmt::Write for Prefix<'_> {
                fn write_str(&mut self, literal: &str) -> fmt::Result {
                    *self.0 = literal.starts_with("draw") || literal.starts_with("multi draw");
                    Err(fmt::Error)
                }
            }
            let _ = fmt::write(&mut Prefix(&mut self.0), format_args!("{value:?}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_app::{TaskPoolPlugin, Update};
    use bevy_diagnostic::FrameCountPlugin;
    use bevy_ecs::{
        schedule::{Schedule, SingleThreadedExecutor},
        system::Commands,
    };
    use bevy_time::TimePlugin;
    use tracing_subscriber::prelude::*;

    fn work(mut commands: Commands) {
        commands.spawn_empty();
    }

    #[test]
    fn profile_samples_real_system_spans_and_expires() {
        let capture = ProfilerCapture::default();
        let env_filter = tracing_subscriber::EnvFilter::builder()
            .parse_lossy(format!("info,{DRAW_TARGET}=trace"));
        let subscriber = tracing_subscriber::registry()
            .with(
                DrawTraceGate(capture.clone()).and_then(
                    ProfileLayer(capture.clone()).with_filter(ProfileFilter(capture.clone())),
                ),
            )
            .with(env_filter);
        tracing::subscriber::with_default(subscriber, || {
            let mut app = App::new();
            app.insert_resource(capture.clone())
                .add_plugins((
                    TaskPoolPlugin::default(),
                    FrameCountPlugin,
                    TimePlugin,
                    ProfilerPlugin,
                ))
                .edit_schedule(Update, |s: &mut Schedule| {
                    s.set_executor(SingleThreadedExecutor::new());
                })
                .add_systems(Update, work);

            // Inactive profiler gates draw trace callsites to zero overhead while keeping normal logs enabled.
            assert!(
                tracing::enabled!(target: "engine_render::test", tracing::Level::INFO),
                "normal INFO logs must remain enabled while profiler is inactive"
            );
            assert!(
                !tracing::enabled!(target: DRAW_TARGET, tracing::Level::TRACE),
                "draw trace callsite must be disabled while profiler is inactive"
            );

            assert_eq!(capture.sample().frame.sequence, 0);
            assert!(
                tracing::enabled!(target: DRAW_TARGET, tracing::Level::TRACE),
                "draw trace callsite must enable immediately after ProfilerCapture::sample()"
            );

            app.update();
            let first = capture.sample();
            assert_eq!(first.frame.sequence, 1);
            assert!(first.frame.main_cpu_ms.is_some());
            assert!(first.frame.render_cpu_ms.is_none());

            tracing::trace!(target: DRAW_TARGET, "multi draw indexed indirect: {:?}, {}x", 0, 3);
            tracing::trace!(target: DRAW_TARGET, "set vertex buffer {}", 0);
            assert_eq!(capture.0.draw_calls.load(Relaxed), 1);

            assert!(
                first
                    .systems
                    .iter()
                    .any(|stat| stat.name.contains("work") && stat.runs == 1),
                "{first:?}"
            );
            assert!(capture.sample().systems.is_empty());
            capture.0.state.lock().unwrap().until = Some(Instant::now());
            app.update();
            assert!(!capture.0.active.load(Relaxed));
            assert!(
                !tracing::enabled!(target: DRAW_TARGET, tracing::Level::TRACE),
                "draw trace callsite must return to disabled once lease expires"
            );
        });
    }
}
