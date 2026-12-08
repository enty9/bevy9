# Bevy9 Engine & Editor

2D/3D игровой движок и десктопный визуальный редактор на базе **Rust + Bevy** (`0.20.0-dev` в корне репозитория), **Bevy Remote Protocol (BRP + WebSocket IPC)** и **Tauri v2 + React/TypeScript**.

> Подробная архитектура и поэтапная дорожная карта находятся в [PLAN.md](./PLAN.md).

---

## Возможности (реализовано на текущий момент)

- **Ядро и проекты (`engine_core`, `engine_runtime`)**
  - Манифест проекта `project.toml`, `ProjectPaths` (`assets/`, `scenes/`, `scripts/`), стабильные `EntityGuid` и `AssetUuid`, режимы `2d` / `3d` / `hybrid`.
  - Запуск runtime в режимах `--headless`, обычном окне (`Window`) и хосте редактора (`Editor`).
- **Сериализация сцен и префабов (`engine_scene`)**
  - Версионированный формат `.level.ron` для 2D/3D-сцен, описателей примитивов, PBR-материалов, спрайтов, света, камер, `SceneGltfModel` и `SceneTilemap`.
  - Многоразовые префабы `.prefab.ron` (`PrefabInstance` / `PrefabMember`) с отслеживанием переопределений, `Apply` и `Revert`.
- **Ресурсы, кэш и 2D/3D-импорт (`engine_assets`)**
  - Индексация `assets/` в `AssetRegistry` и сохранение стабильных UUID и настроек импорта в sidecar-файлах `*.b9meta` (BLAKE3-хэши, граф зависимостей, безопасное перемещение и удаление, кастомный `uuid://` источник и file watcher).
  - Поддержка 2D-текстур (`Linear`/`Nearest`, sRGB, спрайт-атласы `TextureAtlasLayout`), 3D `glTF`/`.glb` и 2D тайлмапов `.tilemap.ron` (`TilemapAsset`).
  - Локальный Derived Data Cache в `.cache/ddc/` (`processed/`, `thumbnails/`, `processor.log`) с асинхронной генерацией 128×128 PNG-миниатюр.
- **Редактор Tauri v2 + React (`engine/editor`)**
  - Потоковый **Offscreen Viewport** через RGBA8-буфер по WebSocket IPC + отсоединяемый **Native Window** режим, 3D/2D навигация камеры, GPU/raycast picking и `W`/`E`/`R` гизмо (`World`/`Local`, snap-шаги).
  - **World Outliner** (иерархия, поиск, Drag-and-Drop переподчинение, пресеты и префабы), **Inspector** по схеме Bevy `registry.schema`, **Undo/Redo** (`Ctrl+Z` / `Ctrl+Y`).
  - **Content Browser** (папки, фильтры, миниатюры, настройки импорта, импорт кнопкой и OS Drag-and-Drop, перетаскивание ассетов во Viewport и в поля `AssetUuid` в Inspector).
- **Игровые подсистемы (этап 5)**
  - Enhanced Input: `.input.ron` с действиями, осями, контекстами и переназначением клавиш через **Gameplay**. Состояния доступны в `Update` и `FixedUpdate`.
  - Rapier 2D/3D: тела и коллайдеры, суставы, сенсоры, лучи и свипы форм, контроллеры персонажа, фиксированный шаг и отладочные контуры.
  - Kira: шины Master/SFX/Music/UI/Voice, 2D/3D-источники, затухание по дистанции, стриминг и предпрослушивание из Content Browser.

---

## Структура репозитория

```text
bevy9/
├── crates/bevy_*             # Модули upstream Bevy (используются по path-зависимостям без правок)
├── PLAN.md                   # Архитектурная дорожная карта проекта
└── engine/                   # Изолированный workspace Bevy9 Engine & Editor
    ├── Cargo.toml
    ├── crates/
    │   ├── engine_core/          # Идентификаторы EntityGuid/AssetUuid, ProjectManifest, расписание EngineSet
    │   ├── engine_sdk/           # Контракт проектных Rust-плагинов: ECS, Rhai и расширения редактора
    │   ├── engine_protocol/      # JSON-RPC (BRP) контракты, WebSocket IPC сообщения и бинарный фрейм-кодек
    │   ├── engine_assets/        # AssetRegistry, *.b9meta, importers, TilemapAsset, .cache/ddc, ThumbnailService
    │   ├── engine_input/         # Input Actions, контексты и сохранение привязок
    │   ├── engine_physics/       # Независимые миры Rapier 2D и 3D
    │   ├── engine_audio/         # Микшер и пространственное аудио Kira / Firewheel (DSP-графы)
    │   ├── engine_vfx/           # GPU compute-частицы (Niagara-модули, .vfx.ron) и 2D-освещение с картами нормалей и мягкими тенями
    │   ├── engine_scene/         # .level.ron, .prefab.ron, 2D/3D/glTF/Tilemap описатели и гидратация
    │   ├── engine_render/        # Offscreen render-target readback, камеры редактора, picking, 2D/3D gizmos
    │   ├── engine_editor_bridge/ # Кастомные BRP-методы engine.* и WebSocket IPC сервер
    │   ├── engine_runtime/       # Бинарник движка (Headless / Window / Editor Host)
    │   ├── engine_build/         # CLI и библиотека cooking и экспорта игр
    │   └── engine_player/        # Автономный плеер для game.pak
    ├── editor/
    │   ├── src-tauri/            # Tauri v2 оболочка и супервизор процесса engine_runtime
    │   └── ui/                   # React + TypeScript UI редактора (Vite)
    └── samples/
        ├── plugin_demo/          # Проект со своим rust_game: индикатор заряда и вкладка Gauges
        ├── sandbox_3d/           # Демо 3D-проекта (шахматная текстура, .glb кристалл, сцена main.level.ron)
        └── sandbox_2d/           # Демо 2D-проекта (пиксель-арт тайлсет 2x2, .tilemap.ron, 2D сцена)
```

---

## Быстрый старт

### Требования

- **Rust** (stable toolchain согласно `rust-version` в [engine/Cargo.toml](engine/Cargo.toml)) + `cargo-tauri` (`cargo install tauri-cli` при необходимости)
- **Node.js** и **pnpm**
- **Linux**: системные пакеты для Bevy (Vulkan/Wayland/X11/ALSA) и Tauri (`webkit2gtk-4.1`, `gtk3`, `librsvg`)

### Установка зависимостей UI

```bash
pnpm --dir engine/editor/ui install
```

### Запуск визуального редактора (Tauri v2)

```bash
cd engine/editor/src-tauri && cargo tauri dev
```

На старте Project Hub позволяет создать проект из шаблона, выбрать недавний проект или сэмпл. После выбора редактор соберёт/запустит `engine_runtime` как дочерний Editor Host. Вернуться в Hub можно кнопкой **Project**.

### Экспорт игры

1. Для проверки этапа 7 создайте в Project Hub проект из шаблона **2D** или **3D**. В **Project Settings** укажите стартовую сцену. Сохраните сцену перед экспортом: упаковщик читает данные с диска.
2. Откройте **Build & Export** (значок коробки рядом с настройками проекта). Выберите профиль **Debug** или **Release** и новую или пустую выходную папку. Нажмите **Build & Run**: в журнале появятся этапы проверки скриптов, cooking, подготовки плеера и упаковки, затем откроется окно игры. Для экспорта без запуска нажмите **Build**.
3. Перенесите выходную папку целиком и запустите `engine_player` (`engine_player.exe` на Windows) рядом с `project.toml` и `game.pak`. Редактор и исходники для запуска не нужны. Повторите проверку со вторым шаблоном в другой пустой папке.

Панель собирает для текущей платформы и требует Cargo и workspace `engine/` (если он не найден автоматически, задайте `BEVY9_ENGINE_DIR`). [Пример экспорта через CLI и headless-проверки](engine/crates/engine_player/README.md).

### Тайлмапы и спрайт-анимация

1. В Project Hub откройте `sandbox_2d`, затем через **Open Scene** выберите [tilemap_and_clips.level.ron](engine/samples/sandbox_2d/scenes/tilemap_and_clips.level.ron). В **Play** объект **Animated tile** падает на карту: клип `Intro` показывает кадры `0, 1` и переходит к зацикленному `Cycle` (`2, 3`). **Pause** останавливает смену кадров, **Step** продвигает симуляцию на один физический тик, **Stop** возвращает спрайт в исходную позицию на кадр `0`. При 4 FPS и 60 Гц один кадр клипа длится 15 тиков.
2. Выберите **Animated tile → Inspector → SpriteAnimation**. Измените последовательность, FPS и **On finish** (следующий клип, этот же клип для повтора или **Hold last frame**), нажмите **Apply clips** и запустите PIE. Чтобы анимировать другой спрайт, назначьте `SpriteDesc.texture` изображение с настроенной **Atlas Grid** и добавьте `SpriteAnimation` через Inspector.
3. В **Content Browser** выберите `demo.tilemap.ron` → **Edit tilemap** либо создайте карту кнопкой **+ Tilemap**. Выберите слой и **Atlas index**. Попробуйте кисть, заливку, ластик и прямоугольник; сетка показывает номера тайлов активного слоя. **Solid on this layer** задаёт коллизию для всех ячеек с выбранным индексом только на этом слое.
4. Нажмите **Save tilemap**: это сохраняет сам ассет и обновляет его экземпляры. Новую карту перетащите во вьюпорт. Включите **Gameplay → Viewport collider outlines** и сравните контуры с нарисованными тайлами до и после правки. Состав сцены и клипы сохраняются отдельно — через **Save Scene**.

### Граф 3D-анимации

1. Откройте `sandbox_3d` → **Open Scene** → [animation_graph.level.ron](engine/samples/sandbox_3d/scenes/animation_graph.level.ron). Выберите **Pennant → Inspector → ModelAnimation**. В **Skeleton hierarchy** видны кости `Base → Tip`, а в **AnimationClip inspector** — клипы `Lean right` и `Lean left`, их длительность, анимируемый узел, число ключей и интерполяция.
2. Нажмите **Play**. В первую секунду верхушка вымпела отклонится вправо, во вторую — влево с меньшей амплитудой: состояние **Left blend** смешивает два клипа с весами 0.25 и 0.75. Затем цикл повторится. На отметке 0.5 с состояния **Right** играет `pickup.wav`. [Скрипт на модели](engine/samples/sandbox_3d/assets/scripts/pennant.rhai) получает `on_animation_event(name)` и обновляет свойства `hits` и `last_marker` (кнопка обновления Inspector). **Pause** фиксирует позу, **Step** продвигает её на один тик, **Stop** восстанавливает сцену и сбрасывает счётчик.
3. В режиме редактирования выберите состояние на схеме. Измените веса входных клипов, переход **On finish** или перетащите ползунок ключа на таймлайне. Ключу можно назначить имя для Rhai, звук шины SFX или оба действия. Нажмите **Apply graph**, затем **Save Scene**. Для другой `.glb`/`.gltf` назначьте ассет в `SceneGltfModel`, включите импорт анимаций и добавьте `ModelAnimation` на ту же сущность.

Переход выполняется в конце самого длинного клипа состояния; короткие клипы удерживают последнюю позу. Переход на себя повторяет состояние, **Hold** оставляет его на последнем кадре.

### Граф материалов

1. Создайте куб или сферу в 3D-сцене, прямоугольник в 2D-сцене либо выберите спрайт. В инспекторе нажмите **Add Component → MaterialGraph**. Для 3D-примитивов доступен `Pbr`; для 2D-примитивов — `Unlit` и `Mask` (порог альфы 0.5); для спрайтов — `Sprite`, где результат умножается на цвет текущего кадра с учётом tint и атласа.
2. В узле **Color** измените RGBA и нажмите **Apply to viewport**: материал обновится без перезагрузки сцены. Для текстуры добавьте узел **Texture**, укажите изображение из проекта и выберите этот узел во входе **Surface → Base Color**. Незаданный вход UV использует UV0 меша. В `Pbr` также доступны `Roughness`, `Metallic`, `Normal` (RGB в касательном пространстве, для карты нормалей отключите sRGB) и `Emissive`.
3. Попробуйте соединить `Time → Sin → Multiply` (второй вход `Multiply` — `Color`), затем подключите результат к **Emissive**. Неверные типы и циклы отображаются в инспекторе; последнее принятое состояние остаётся во вьюпорте. **Undo/Redo** отменяет и повторяет применения. **Save Scene** сохраняет граф вместе со сценой, удаление компонента возвращает базовый материал.

### Профилировщик и графика

1. Откройте нижнюю вкладку **Profiler**. Она показывает интервал кадра, CPU-время основного мира и рендера, число сущностей, память пикселей изображений на CPU и буферов мешей на GPU. В таблице — суммарное и пиковое время систем за последний интервал опроса. Замеры систем включают вложенную работу и могут перекрываться. **Tracked draws** считает отправки через отслеживаемые проходы Bevy; один multi-draw — одна отправка. При паузе или закрытии вкладки сбор прекращается через две секунды без опроса.
2. Во вьюпорте сравните **Low / Medium / High / Ultra**. Low использует малые карты теней и минимум эффектов, Medium добавляет SMAA, High — для 3D TAA, SSAO и Bloom, Ultra — также SSR и объёмный туман в сценах с объёмами. В 2D используется SMAA начиная с Medium. Выберите **Project (…)** для возврата к настройкам проекта. Профиль из **Project Settings → Render profile** применяется к редактору и standalone-игре при следующем запуске. Старые значения `performance`, `balanced`, `quality` читаются как `low`, `medium`, `high`.
3. В 3D переключите **Lit / Unlit / Wireframe / Normals / Depth**. **Unlit** показывает базовый цвет непрозрачных материалов deferred-прохода; прозрачные и forward-only материалы, в том числе PBR-графы, в этот буфер не попадают. **Wireframe** накладывает рёбра поверх сцены и доступен на поддерживаемых GPU. Диагностические режимы относятся к камере редактирования и не применяются в PIE.

### Проектный плагин на Rust

[Plugin Demo](engine/samples/plugin_demo) содержит индикатор заряда. Его [проектный крейт](engine/samples/plugin_demo/rust_game/src/lib.rs) реализует `engine_sdk::EnginePlugin`: регистрирует отражённый компонент `Gauge`, систему отрисовки, загрузчик подписей `.dial` и Rhai-функцию `gauge_fraction(percent)`. Код статически линкуется с хостом и плеером; после изменения Rust-кода пересоберите соответствующий бинарник.

1. Из корня репозитория соберите хост и запустите с ним Tauri (пример для Linux/macOS):

   ```sh
   cargo build --locked --manifest-path engine/Cargo.toml -p plugin_demo --features host --bin plugin_host
   export BEVY9_RUNTIME_BIN="$PWD/engine/target/debug/plugin_host"
   (cd engine/editor/src-tauri && cargo tauri dev)
   ```

   В Windows укажите абсолютный путь к `plugin_host.exe` в `BEVY9_RUNTIME_BIN`. Переменная выбирает хост на весь сеанс редактора.
2. Откройте **Plugin Demo** в Project Hub. Выберите **Battery → Gauge** и передвиньте **Charge (%)**: длина зелёной полосы изменится. В нижней вкладке **Gauges** нажмите **Refresh**: рядом с подписью из `battery.dial` появится новое значение. Проверьте **Undo / Redo** и **Save Scene**.
3. Нажмите **Build & Export → Build & Run** либо выполните `cargo run --manifest-path engine/Cargo.toml -p engine_build -- --project engine/samples/plugin_demo --output /путь/к/новой/папке`. При наличии `rust_game/Cargo.toml` экспортер собирает бин `game_player` с feature `player` и помещает его рядом с `game.pak` под именем `engine_player`. Для этой сборки Cargo использует `--locked`; храните lock-файл проекта в репозитории. Параметр `--player` по-прежнему принимает готовый бинарник.

Для своего проекта скопируйте структуру [rust_game](engine/samples/plugin_demo/rust_game/Cargo.toml) и укажите пути к той же ревизии движка. `build` подключает системы и `AssetLoader` через Bevy `App`, а `register_scene_component` включает тип в сериализацию сцен, префабов и PIE. В `register_editor` можно зарегистрировать запрос `game.*`, вкладку-таблицу по JSON Schema (массив объектов со скалярными столбцами) и числовой виджет инспектора (`minimum`, `maximum`, `multipleOf`). UI получает объявления через `engine.extensions.list`; изменения полей проходят через обычный стек Undo/Redo.

### Визуальный скриптинг и аудиографы

1. В `sandbox_3d` откройте в **Content Browser** скрипт [visual_demo.rhai](engine/samples/sandbox_3d/assets/scripts/visual_demo.rhai). Редактор загрузит соседний `.vscript.ron`. Выберите узел вращения и найдите соответствующую строку в сгенерированном Rhai. **Save & Compile** сохраняет оба файла. Назначьте скрипт через `ScriptComponent` мешу без другого скрипта: в **Play** он должен вращаться вокруг Y.
2. Откройте [audio/tone.agraph.ron](engine/samples/sandbox_3d/assets/audio/tone.agraph.ron): параметр `level` управляет громкостью синусоиды 220 Гц. Нажмите **Preview** и сравните форму сигнала и RMS при `level = 0` и `0.15`. Это расчёт буфера без звукового устройства: при нулевой громкости RMS должен быть нулём. Новый граф можно создать из **Content Browser**, сохранить и повторно открыть.
3. Для прослушивания выберите **Project Settings → Audio backend → Firewheel**, сохраните настройки и заново откройте проект. Добавьте на сущность `AudioGraphEmitter`, укажите **Graph Path** `audio/tone.agraph.ron`, включите **Enabled** и **Autoplay**. В **Play** меняйте `level` ползунком графа; **Stop** останавливает тон. Из Rhai на этой же сущности параметр можно задать вызовом `audio.set_graph_param("level", 0.1)`. Старые проекты без `[audio].backend` используют Kira; потоковое воспроизведение клипов доступно через Kira, Firewheel декодирует клипы в память.
4. Для пространственной проверки выберите у источника `Scene3D`, добавьте `AudioListener` на камеру, а `ReverbVolume` — в область, через которую она проходит. При входе слушателя в объём меняется реверберация; твёрдый коллайдер между слушателем и источником приглушает звук. `Global` подходит для проверки тона без пространственных эффектов источника.

### VFX / GPU-частицы и 2D-освещение

1. Включите подсистему в **Project Settings → VFX & 2D Lighting** (`[vfx]` в `project.toml`: `enabled = true`, `lighting_2d = true`, при необходимости задайте `max_particles_per_emitter` и `shadow_ray_steps`), сохраните настройки и перезапустите хост редактора. Старые проекты без `[vfx]` сохраняют прежнее поведение с выключенными VFX и 2D-освещением.
2. В **Content Browser** откройте [vfx/sparks.vfx.ron](engine/samples/sandbox_3d/assets/vfx/sparks.vfx.ron) (в `sandbox_3d`) или [vfx/fireflies_2d.vfx.ron](engine/samples/sandbox_2d/assets/vfx/fireflies_2d.vfx.ron) (в `sandbox_2d`), либо создайте новый эффект кнопкой **+ New VFX**. Настройте эмиттеры, формы спавна (`Point`, `Sphere`, `Box`, `Cone`, `Circle2D`), стек модулей (`Gravity`, `Drag`, `Turbulence`, `Vortex`, `SizeOverLifetime`, `ColorOverLifetime`, `VelocityOverLifetime`, `Collision`), отредактируйте кривые и градиент цвета с живым предпросмотром и сохраните (`Ctrl+S`).
3. Перетащите `.vfx.ron` из **Content Browser** во Viewport или создайте `VfxEmitter` через **Outliner → + Add**. В Inspector доступны выбор ассета по UUID, кнопка **Edit VFX Effect** и **Trigger Burst**. В режиме редактирования отображаются гизмо области спавна и плоскостей столкновений; при запуске **Play (PIE)** гизмо скрываются, GPU-буферы частиц сбрасываются и начинают симуляцию, а при **Stop** возвращаются в исходное состояние.
4. Для 2D-освещения в 2D-сцене добавьте через **Outliner → + Add** источники `PointLight2d`, `SpotLight2d` или `DirectionalLight2d`, отбрасыватель теней `ShadowCaster2d` (круг, ориентированный прямоугольник или отрезок) и компонент `NormalMap2d` на спрайт (карта нормалей в касательном пространстве или процедурный купол), а также при необходимости `Lighting2dSettings` для настройки ambient, высоты нормалей и жёсткости полутени.

### Навигация: поверхности 2D и 3D

1. В **Project Settings → Navigation** включите навигацию и перезапустите хост. Это сохраняет `[navigation] enabled = true` в `project.toml`; по умолчанию навигация выключена.
2. Откройте `sandbox_2d/scenes/tilemap_and_clips.level.ron` и выберите **Tilemap** либо `sandbox_3d/scenes/main.level.ron` и выберите **Floor**. Компонент `NavSurface` с включённым **Show mesh** показывает границы проходимых треугольников. На другой сущности добавьте `NavSurface` через Inspector и назначьте `.nav.ron` по UUID.
3. Формат версии 1: [TileLayer](engine/samples/sandbox_2d/assets/navigation/ground.nav.ron) строит пол из нарисованных не-solid ячеек одного слоя; [Geometry](engine/samples/sandbox_3d/assets/navigation/floor.nav.ron) отбирает обращённые вверх треугольники по уклону. Для триангулированных XY-полигонов используйте `Polygons(vertices: [(0.,0.), (4.,0.), (0.,4.)], triangles: [(0,1,2)])`. Соседние грани должны разделять индексы ребра, одного общего угла недостаточно.
4. В игровой Rust-системе `surface.mesh(&meshes)` возвращает готовую сетку из `Assets<NavMesh>`. `mesh.find_path(start, goal, tolerance)` принимает точки **в локальных координатах поверхности** и допуск по высоте. Результат — точки на поверхности, проходящие через общие рёбра, либо `None`, если точки вне сетки или путь отрезан. Запрос рассчитан на точечного агента.

**Агенты и дерево поведения (PIE).** В `sandbox_2d` откройте `scenes/tilemap_and_clips.level.ron`, в `sandbox_3d` — `scenes/patrol.level.ron`. Нажмите **Play**, выберите **Patrol** в Outliner: **Behavior debugger** в инспекторе показывает состояние движения и путь к текущему листу, например `Sequence[0] / Selector[1] / MoveTo`. В 2D недоступная клетка переключает селектор на запасную цель, в 3D шар расходится со встречным кубом. **Pause** замораживает движение и ожидание, **Step** продвигает симуляцию, **Stop** возвращает исходные позиции.

Чтобы добавить своего агента, сделайте его **непосредственным потомком** `NavSurface`, добавьте `NavAgent` и задайте `goal`, `speed`, `radius`, `snap_height` в локальных единицах поверхности. Агент сам двигает свой `Transform`; визуальное смещение спрайта или модели задавайте дочерним объектом. Для патруля добавьте `BehaviorTree`, назначьте UUID `.btree.ron` и включите `repeat`. [Пример дерева](engine/samples/sandbox_2d/assets/navigation/patrol.btree.ron): `Sequence` требует успеха всех детей, `Selector` переходит к следующему при неудаче, `MoveTo` запрашивает маршрут, `Wait` отсчитывает секунды симуляции. `radius` задаёт дистанцию обхода других агентов той же поверхности. Он не расширяет препятствия на NavMesh; в тесном проходе агент может уступать (`Yielding`).

### Стриминг подуровней

1. В `sandbox_3d` включите **Project Settings → World Partition**, сохраните настройки и перезапустите хост. Это задаёт `[world_partition] enabled = true` в `project.toml`.
2. Откройте [scenes/streaming.level.ron](engine/samples/sandbox_3d/scenes/streaming.level.ron), нажмите **Play** и сфокусируйте вьюпорт. Зонд стартует при `X = −2`: виден жёлтый куб. Удерживайте **D** до перехода через `X = 0`: куб выгружается, появляется голубая сфера. **A** возвращает зонд в западную ячейку. **Stop** восстанавливает сцену без загруженных объектов. Для экспорта укажите эту сцену как **Startup scene**.
3. Для своей сцены добавьте `StreamingSource` на постоянную игровую сущность и назначьте `.partition.ron` в Inspector. [Пример индекса](engine/samples/sandbox_3d/assets/world/demo.partition.ron) связывает `coord` с UUID файла `.level.ron` в `assets/`. Размер ячейки `cell_size` задаётся в мировых единицах, `radius` — в ячейках (`0` — только текущая, `1` — квадрат 3×3). В 2D сетка лежит в XY, в 3D и Hybrid — в XZ. Несколько источников могут удерживать один подуровень.

Координаты объектов задаются в самом подуровне (с опциональным `f64`-смещением `origin: (x, y, z)` на ячейке в `.partition.ron` для больших миров): ячейка определяет **когда** загрузить уровень, а `origin` — его мировое начало координат. Иерархия должна быть локальной для уровня, а `EntityGuid` — уникальными во всём мире. При выгрузке игровое состояние объектов не сохраняется: повторный вход читает авторский уровень. Чтение файлов асинхронно; применение содержимого отдельного уровня к ECS выполняется на игровом потоке.

**Floating Origin (сдвиг начала координат).** Откройте [scenes/floating_origin.level.ron](engine/samples/sandbox_3d/scenes/floating_origin.level.ron) при включённом **Project Settings → World Partition**, нажмите **Play**, выберите **Traveler (A/D)** в Outliner и сфокусируйте вьюпорт. Удерживайте **D**: по мере пересечения порога `threshold: 8.0` корневые трансформации, 2D/3D физика Rapier, мировые GPU-частицы и редакторская камера смещаются к `(0, 0, 0)`, `Pinned Horizon Marker` (`OriginPinned`) остаётся на месте, а в инспекторе **Floating origin** показывает накопленное `f64`-смещение (`Origin offset`), мировую координату (`World position`) и число сдвигов (`Shifts`). При `X ≥ 1000` из [horizon.partition.ron](engine/samples/sandbox_3d/assets/world/horizon.partition.ron) загружается удалённый подуровень `far_beacon.level.ron` с `origin: (1000.0, 0.0, 0.0)`. **Pause** замораживает сдвиги, **Step** выполняет шаг, **Stop** сбрасывает `WorldOrigin` и возвращает исходную сцену.

Для своей сцены добавьте компонент `FloatingOrigin { threshold }` на постоянную игровую сущность (или её камеру-потомка) и при необходимости `OriginPinned` на скайбокс или фоновые риги. В режиме `2D` ось Z не смещается, сохраняя порядок слоёв спрайтов.

### Ландшафт и фолиаж

1. В `sandbox_3d` откройте **Project Settings → Terrain & Foliage**, включите **Enable Terrain heightfields & GPU-instanced Foliage** (`[terrain] enabled = true`, `max_foliage_instances = 32768`), сохраните настройки и перезапустите хост. Старые проекты без `[terrain]` сохраняют прежнее поведение.
2. Откройте [scenes/terrain_foliage.level.ron](engine/samples/sandbox_3d/scenes/terrain_foliage.level.ron). На сцене загружается холмистый 4-слойный ландшафт [meadow.terrain.ron](engine/samples/sandbox_3d/assets/terrain/meadow.terrain.ron) (Grass / Dirt / Rock / Snow) со статическим коллайдером `Heightfield` в `rapier3d`, GPU-инстансированная растительность [meadow.foliage.ron](engine/samples/sandbox_3d/assets/terrain/meadow.foliage.ron) (трава, кусты, деревья и камни с ветровым покачиванием и distance culling кластеров) и динамический шар **Rolling Ball**.
3. Выберите **Meadow Terrain** в Outliner → в Inspector откроется **Terrain Sculpt & Splat**. Нажмите **Sculpt / Paint in Viewport** (или выберите режим `Raise`, `Lower`, `Smooth`, `Flatten`, `Noise`, `Paint Layer`), настройте радиус, силу и falloff и рисуйте ЛКМ прямо во вьюпорте (на поверхности отображается кольцо кисти; `Esc` выходит из режима кисти). При включённом **Auto-resnap linked foliage** растительность автоматически подстраивается под изменённый рельеф. Проверьте **Undo/Redo**, **PBR Splat Layers** (цвет, текстура альбедо, UV scale, roughness) и **Save .terrain.ron**.
4. Выберите **Meadow Foliage** → в Inspector откроется **Foliage Instancing & Scatter**. Нажмите **Paint Foliage in Viewport** для кисти `Paint` / `Erase`, либо используйте **Scatter** (выбор вида, числа инстансов и seed), **Resnap** и каталог видов (процедурные `GrassClump`/`Bush`/`StylizedTree`/`Rock` или кастомный `.glb`/`.gltf`), затем **Save .foliage.ron**.
5. Нажмите **Play (PIE)**: режим кисти автоматически отключается, **Rolling Ball** падает и катится по актуальной поверхности `Heightfield`, а **Stop** возвращает исходное состояние сцены. Новый ландшафт или слой растительности можно создать из контекстного меню **Content Browser → Create Asset → Terrain / Foliage** или перетащить `.terrain.ron`/`.foliage.ron` во вьюпорт.

### Сетевая репликация и мультиплеер

1. В `sandbox_3d` откройте **Project Settings → Networking & Replication**, включите **Enable network replication, RPCs & prediction** (`[networking] enabled = true`, `tick_rate = 60`, `snapshot_rate = 20`, `default_port = 7777`), сохраните настройки и перезапустите хост. Старые проекты без `[networking]` сохраняют прежнее поведение.
2. Откройте [scenes/multiplayer_arena.level.ron](engine/samples/sandbox_3d/scenes/multiplayer_arena.level.ron). На сцене размещены:
   - **Network Session** (`NetSession`), привязанный по UUID к профилю [arena.net.ron](engine/samples/sandbox_3d/assets/net/arena.net.ron) (`ListenServer`, 1 симулируемый loopback-клиент в PIE);
   - **Predicted Player** (`Replicated` + `PredictedController` + `NetworkView`) с локальным предсказанием движения `WASD`/`Space` и серверной реконсиляцией;
   - **Server Beacon** (`Replicated` + `ReplicatedState` + [net_beacon.rhai](engine/samples/sandbox_3d/assets/scripts/net_beacon.rhai)), демонстрирующий серверное перемещение, реплицируемое состояние (`net.set_state`), RPC-события (`net.send_entity_rpc` / `on_rpc`) и пространственную релевантность (`relevancy_radius = 25.0`).
3. Выберите **Network Session** или **Server Beacon** в Outliner → в Inspector откроется панель **Networking & Replication** (статус роли, тик, подключённые пиры с RTT/потерями/трафиком, счётчик реконсиляций, живые пресеты **Network Conditioner** (`LAN`, `Broadband`, `Lossy Wi-Fi`, `Bad Mobile`) и форма отправки тестовых RPC, а также встроенный редактор `.net.ron`).
4. Нажмите **Play (PIE)**: в панели **Networking & Replication** подключится симулируемый PIE-клиент, **Server Beacon** начнёт двигаться и обновит `status = "online"`, а кнопка **Send RPC** (`ping`) покажет ответ `pong` в журнале RPC. Переключайте **Pause / Step / Stop** — на **Stop** сессия чисто закрывается и возвращает исходные трансформации и `ReplicatedState`.
5. Для экспортированного автономного плеера (`engine_player`) поддерживаются флаги запуска выделенного сервера и клиента по UDP:

```bash
# Авторитетный сервер
./engine_player --headless --net-role server --net-bind 127.0.0.1:7777

# Подключение клиента
./engine_player --net-role client --net-connect 127.0.0.1:7777
```

### Запуск standalone `engine_runtime`

```bash
# 3D-сцена в окне
cargo run --manifest-path engine/Cargo.toml -p engine_runtime -- --project engine/samples/sandbox_3d

# 2D-сцена в окне
cargo run --manifest-path engine/Cargo.toml -p engine_runtime -- --project engine/samples/sandbox_2d

# Headless прогон нескольких кадров (для CI / smoke-проверок)
cargo run --manifest-path engine/Cargo.toml -p engine_runtime -- --project engine/samples/sandbox_3d --headless --max-frames 5
```

---

## Основные горячие клавиши редактора

- **Viewport (3D)**: `ПКМ + WASD / Q / E` — свободный полёт, `Alt + ЛКМ` / `СКМ` — вращение/панорама, колесо мыши — зум камеры, `F` — фокус на выбранном объекте
- **Viewport (2D)**: `ПКМ` / `СКМ` — панорамирование, колесо мыши — масштабирование камеры
- **Трансформация**: `W` — перемещение, `E` — поворот, `R` — масштаб, `Ctrl` (удержание) — привязка к сетке
- **Правка и файлы**: `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) — Undo / Redo, `Ctrl+S` — сохранить сцену, `Delete` — удалить выбранный узел

## Проверка этапа 5 в редакторе

1. Откройте `sandbox_2d` или `sandbox_3d` и включите **Gameplay → Viewport collider outlines**. Сравните контуры пола, динамических тел и `Trigger zone` с геометрией сцены. Чтобы увидеть падение и отскок, запустите проект в отдельном окне с `--physics-debug`:

   ```bash
   cargo run --manifest-path engine/Cargo.toml -p engine_runtime -- --project engine/samples/sandbox_3d --physics-debug
   ```

2. Выберите объект во вьюпорте. Клавиша `F` фокусирует камеру; переназначьте `editor_focus` в **Gameplay → Input bindings** и проверьте новую привязку. После нажатия на текущую привязку можно нажать клавишу или выбрать кнопку мыши, кнопку либо ось геймпада. Кнопка **Reset** восстанавливает авторскую привязку. Настройки сохраняются отдельно для проекта; для этого у проекта должен быть постоянный `project.id`. `project.input_mapping` указывается относительно `assets_dir`.
3. Импортируйте WAV, OGG/Vorbis, MP3 или FLAC. Выберите клип в **Content Browser → Audio → Play preview** и измените уровень `UI` или `MASTER` в **Gameplay → Audio mixer**. Если нужен тестовый файл: `python3 engine/samples/make_audio_preview.py /tmp/bevy9-preview.wav`.
4. Для пространственного звука добавьте `AudioEmitter` объекту, выберите его `clip` и установите `Scene2D` или `Scene3D`. Разместите `AudioListener` на игровой камере (в сэмплах он уже есть) и нажмите **Preview emitter** в Inspector. Перемещайте объект и меняйте громкость выбранной шины. `min_distance` и `max_distance` задаются в единицах сцены; у 2D-спрайтов это обычно пиксели. Чтобы источник включался в standalone, задайте `autoplay`.

В редакторе коллайдеры выбранных объектов видны и при выключенном глобальном показе контуров. Content Browser использует шину UI, а предпрослушивание `AudioEmitter` — шину самого источника. Симуляция и автозапуск источников доступны в standalone; Play-In-Editor относится к этапу 6.

Для игрового кода используйте `ActionState::get` в `Update` или `FixedActionState::get` в `FixedUpdate`, `PhysicsWorld2D` / `PhysicsWorld3D` для запросов и импульсов, `CharacterMotion2D` / `CharacterMotion3D` для управления кинематическим персонажем. `CollisionEvent` и `TriggerEvent` доступны через ECS Observers.

---

## Проверки и тесты

```bash
# Тесты Rust workspace
cargo test --manifest-path engine/Cargo.toml -j 2 --workspace
cargo test --manifest-path engine/Cargo.toml -p engine_input -p engine_physics -p engine_audio

# Линтинг без предупреждений
cargo clippy --manifest-path engine/Cargo.toml --workspace --all-targets -- -D warnings

# Проверка Tauri-обёртки и React/TypeScript UI
cargo check --manifest-path engine/editor/src-tauri/Cargo.toml
pnpm --dir engine/editor/ui typecheck
pnpm --dir engine/editor/ui build
```

---

## Лицензия

Движок Bevy в составе репозитория распространяется под двойной лицензией **MIT / Apache-2.0** ([LICENSE-MIT](LICENSE-MIT), [LICENSE-APACHE](LICENSE-APACHE)). Код Bevy9 под каталогом `engine/` использует ту же совместимую модель лицензирования `MIT OR Apache-2.0`.
