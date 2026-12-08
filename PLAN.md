# План разработки игрового движка на базе Bevy (`bevy9`)

## 1. Контекст репозитория и зафиксированные решения

### База репозитория

- **Исходная кодовая база:** форк Bevy `0.20.0-dev` (Rust edition `2024`, MSRV `1.96.0`, `wgpu 30`) в репозитории `/home/enty/Projects/bevy9`.
- **Текущая ветка разработки:** `dev` (синхронизирована с `main` / `origin/main` на стартовом коммите). Вся разработка ведётся в `dev`; слияние `dev` в `main` выполняется только пользователем вручную.
- **Опора на встроенные возможности Bevy `0.20.0-dev`:**
  - `bevy_ecs` — отношения сущностей (`ChildOf`/`Children`, `Relationship`), реактивные наблюдатели (`Observer` / `On<E>`), lifecycle hooks, `hotpatching`;
  - `bevy_reflect` — единый реестр типов `AppTypeRegistry`, `reflect_auto_register`, `reflect_functions` для инспектора, сериализации и скриптинга;
  - `bevy_remote` — встроенный JSON-RPC сервер BRP (`RemotePlugin`, `RemoteHttpPlugin`), подписки `+watch` и экспорт схем типов (`registry.schema`);
  - `bevy_world_serialization` и `bevy_scene` — сериализация мира (`DynamicWorld`, `.scn.ron`) и композиционные шаблоны BSN (`Scene`, `Template`);
  - `bevy_render`, `bevy_pbr`, `bevy_sprite`, `bevy_camera`, `bevy_solari` — двухпоточный конвейер рендера, `RenderTarget::Image` + `GpuReadbackPlugin`, Forward/Deferred PBR, 2D-спрайты и `Text2d`, экспериментальные `meshlet` и `bevy_solari`;
  - `bevy_asset` — асинхронный `AssetServer`, `AssetProcessor`, `file_watcher`;
  - `bevy_animation`, `bevy_picking`, `bevy_gizmos`, `bevy_settings` — анимационные графы, 2D/3D picking, отладочные гизмо, TOML-настройки.

### Зафиксированные архитектурные решения

1. **Изоляция кода в `engine/`:** весь код движка, утилит сборки и редактора размещается в отдельной директории `engine/` рядом с существующими крейтами Bevy (`crates/bevy_*`). Сами крейты Bevy не модифицируются без острой необходимости, чтобы сохранять возможность обновления из upstream и не утяжелять компиляцию.
2. **Вьюпорт редактора — Вариант A (`ViewportTransport`):** единое окно Tauri + React + TypeScript со встроенным `<canvas>`-вьюпортом (offscreen-рендер Bevy в `RenderTarget::Image` + `GpuReadback` + локальный IPC-стрим кадров и пересылка ввода из UI) **плюс** кнопка открепления/прикрепления нативного окна Bevy (`Detach / Attach`) для работы с максимальным нативным FPS.
3. **Игровой скриптинг — Rhai:** 100% чистый Rust-рантайм `rhai` за абстракцией `ScriptBackend` в `engine_scripting` и мостом к ECS через `bevy_reflect` (`AppTypeRegistry` + `reflect_functions`), с последующей поддержкой визуального графа поверх того же рантайма.
4. **Физика и звук:**
   - физика строится внутри собственного фасада `engine_physics` поверх **`rapier3d`** и **`rapier2d`** (гарантированная совместимость с Bevy `0.20.0-dev` и единый ECS-подход для 2D и 3D);
   - звук строится сразу поверх **`kira`** за трейтом `AudioBackend` в `engine_audio` с заделом под добавление бэкенда **`firewheel`** для нодового DSP-графа (аналог MetaSounds).
5. **Кроссплатформенность и паритет 2D/3D:** архитектура ориентирована на Linux/Windows/macOS без жёсткой привязки к ОС-специфике (и с сохранением совместимости с будущим Web/WASM там, где возможно); **2D и 3D поддерживаются равнозначно с самого начала** (сцены, камеры, picking, гизмо, ассеты, физика, звук и шаблоны проектов).

### Учёт особенностей текущего репозитория и окружения

- **Правила `.gitignore`:** корневой `.gitignore` игнорирует `Cargo.lock` и `assets/**/*.meta`. При инициализации `engine/` необходимо завести собственный `engine/.gitignore`, который игнорирует `target/`, `node_modules/`, `dist/`, `.cache/` (DDC), но **не** игнорирует `.meta`-файлы ассетов движка и тестовых сэмплов (и явно определяет политику по `engine/Cargo.lock` для воспроизводимости сборок).
- **Независимый Cargo Workspace:** `engine/Cargo.toml` объявляется с собственной секцией `[workspace]`, чтобы `cargo check` / `cargo test` внутри `engine/` не запускали пересборку 62 крейтов, примеров и бенчмарков из корневого workspace Bevy, но при этом подключали локальные крейты из `../crates/bevy_*` по `path`.
- **Локальный тулчейн (проверено в окружении):** `rustc 1.96.0`, `cargo 1.96.0`, линкер `lld` (`/usr/bin/lld`), `clang`, `node v24.22.3`, `pnpm 12.21.0`, `cargo-tauri`, системные библиотеки `webkit2gtk-4.1`, `gtk+-3.0`, `gtk4`, `vulkan`, `wayland-client`, `x11`, `alsa`.

---

## 2. Целевая структура директории `engine/`

```text
engine/
├── Cargo.toml                         # Независимый workspace движка и общие зависимости
├── .gitignore                         # Локальные правила игнорирования для engine/ и editor/ui
├── .cargo/
│   └── config.toml                    # Настройки быстрой сборки (lld и др.) для локальной среды
├── crates/
│   ├── engine_core/                   # Ядро: App-обвязка, EntityGuid, WorldMode, ProjectManifest, EngineSet
│   ├── engine_protocol/               # Общие контракты IPC/BRP, типы ввода и бинарный протокол кадров вьюпорта
│   ├── engine_scene/                  # Сцены (.level.ron), префабы (.prefab.ron), 2D/3D пресеты, PIE snapshot
│   ├── engine_render/                 # Профили 2D/3D рендера, камеры, сетки, outline, ViewportTransport
│   ├── engine_assets/                 # Asset Registry, .meta/UUID, 2D/3D импортеры, DDC, миниатюры, .pak reader
│   ├── engine_input/                  # Enhanced Input: Actions, Axis1D/2D/3D, Mapping Contexts, Triggers
│   ├── engine_physics/                # Единый фасад физики: 3D (rapier3d) и 2D (rapier2d), FixedUpdate, debug
│   ├── engine_audio/                  # Фасад аудио: AudioBackend trait, бэкенд kira (и далее firewheel), шины
│   ├── engine_scripting/              # ScriptBackend trait, рантайм Rhai, Reflect-мост, hot-reload
│   ├── engine_editor_bridge/          # Плагин Engine Host: расширение BRP, WS IPC, picking, гизмо, Undo/Redo, PIE
│   ├── engine_build/                  # Граф зависимостей, cooking ассетов, сборка .pak, экспорт игр
│   ├── engine_runtime/                # Бинарник движка (--editor / --play / --headless)
│   └── engine_player/                 # Облегчённый релизный бинарник игры без редакторских зависимостей
├── editor/
│   ├── src-tauri/                     # Tauri v2 Rust-хост (менеджер проектов, запуск engine_runtime, ФС-диалоги)
│   └── ui/                            # React + TypeScript + Vite интерфейс редактора
├── samples/
│   ├── empty_project/                 # Минимальный пустой проект для smoke-тестов runtime
│   ├── sandbox_3d/                    # Демонстрационный 3D-проект (физика, свет, ввод, звук, Rhai)
│   └── sandbox_2d/                    # Демонстрационный 2D-проект (спрайты, физика 2D, камера, звук, Rhai)
└── templates/
    ├── template_2d/                   # Шаблон нового 2D-проекта
    ├── template_3d/                   # Шаблон нового 3D-проекта
    └── template_hybrid/               # Шаблон гибридного 2D/3D-проекта
```

### Краткое назначение ключевых модулей

- **`engine_core`**: определяет `EngineCorePlugin`, стабильный идентификатор `EntityGuid` (UUID v4/v7), режим мира `WorldMode` (`Mode2D`, `Mode3D`, `Hybrid`), манифест проекта `ProjectManifest` (`project.toml`), фиксированные наборы систем `EngineSet` (`Input`, `ScriptFixed`, `Physics`, `Gameplay`, `Audio`, `EditorSync`) и интеграцию пользовательских настроек через `bevy_settings`.
- **`engine_protocol`**: единые структуры команд/событий для Tauri, React UI и `engine_editor_bridge`, схема бинарного кадра offscreen-вьюпорта (`FrameHeader` + пиксели/сжатие) и событий пересылаемого ввода (`ForwardedInputEvent`).
- **`engine_scene`**: сериализация уровней (`.level.ron`) и префабов (`.prefab.ron`) поверх `bevy_world_serialization` с сохранением стабильных `EntityGuid` вместо эфемерных `Entity` ID, 2D/3D базовыми объектами и механизмом снятия/восстановления снимка мира для Play-In-Editor.
- **`engine_render`**: настройка 2D и 3D конвейеров рендера, редакторские камеры (3D orbit/fly и 2D pan/zoom), процедурные сетки (`Grid3D` / `Grid2D`), контур выделения, профили качества и абстракция `ViewportTransport` (единовременно поддерживающая offscreen `RenderTarget::Image` + `GpuReadback` для `<canvas>` и переключение в откреплённое нативное окно Bevy).
- **`engine_assets`**: управление `.meta`-файлами с `AssetUuid`, индексация в `AssetRegistry`, отслеживание зависимостей, импорт 3D (glTF/GLB, меши, PBR-материалы) и 2D (текстуры, `TextureAtlasLayout`, спрайты, `TilemapAsset`), локальный DDC на базе `bevy_asset::AssetProcessor`, генерация миниатюр и чтение упакованных `.pak`-архивов.
- **`engine_input`**: декларативные действия `InputAction`, оси (`Bool`, `Axis1D`, `Axis2D`, `Axis3D`), приоритетные контексты `InputMappingContext`, триггеры (`Pressed`, `Released`, `Hold`, `Tap`, `Chord`) и модификаторы (`Deadzone`, `Scale`, `Invert`, `Swizzle`) с сохранением пользовательских привязок.
- **`engine_physics`**: общий слой типов (`PhysicsMaterial`, `CollisionLayers`, `TriggerEvent`, `CollisionEvent`, `FixedTransform` с интерполяцией) и два равноправных бэкенда — `rapier3d` и `rapier2d`, включая raycast/shapecast, суставы, контроллеры персонажа 2D/3D и визуализацию через `bevy_gizmos`.
- **`engine_audio`**: абстракция `AudioBackend`, стартовый бэкенд на `kira` (шины `Master`/`SFX`/`Music`/`UI`/`Voice`, фильтры и эффекты шин, 2D/3D пространственное затухание, пул источников, стриминг длинных треков), к которому на позднем этапе добавляется бэкенд `firewheel`.
- **`engine_scripting`**: абстракция `ScriptBackend`, реализация на `rhai` с лимитами памяти/операций (песочница), `ScriptComponent` с параметрами для инспектора, автоматический доступ к отражённым компонентам через `AppTypeRegistry` и горячая перезагрузка `.rhai`-скриптов.
- **`engine_editor_bridge`**: соединяет Engine Host и редактор — расширяет `bevy_remote`, поднимает WebSocket IPC для стрима кадров, ввода и событий в реальном времени, реализует 2D/3D picking, 2D/3D гизмо трансформации, транзакционный стек Undo/Redo и управление PIE.
- **`engine_build`, `engine_runtime`, `engine_player`**: разделение среды разработки (`engine_runtime` со всеми редакторскими мостами) и чистого клиентского бинарника (`engine_player`) плюс автоматизированный экспорт игр (`engine_build`).

---

## 3. Поэтапный план разработки (Этапы 0–10)

### Этап 0 — Инициализация workspace `engine/` и базовый runtime

- **Цель:** развернуть изолированный Cargo workspace внутри `engine/`, зафиксировать базовые типы ядра и получить рабочий исполняемый файл `engine_runtime`, собирающийся и проходящий проверки поверх локального Bevy `0.20.0-dev`.
- **Результат:** компилируемый workspace `engine/` с крейтами `engine_core` и `engine_runtime`, способный запускаться в `--headless` и `--window` режимах и читать `project.toml` из `engine/samples/empty_project`.
- **Зависимости:** нет (опора на существующие крейты в `crates/bevy_*`).
- **Задачи:**
  - `0.1` **Инициализация workspace и правил репозитория для `engine/`:** создать `engine/Cargo.toml` (независимый `[workspace]`, `edition = "2024"`, зависимости на `../crates/bevy_*`), `engine/.gitignore` (исключение `target/`, `node_modules/`, `dist/`, `.cache/` с явным сохранением `.meta` в `engine/`) и при необходимости локальный профиль быстрой сборки с `lld` и опцией `dynamic_linking`.
  - `0.2` **Крейт `engine_core`:** реализовать `EngineCorePlugin`, компонент `EntityGuid` (стабильный UUID + индекс быстрого поиска `EntityGuidMap`), ресурс `WorldMode` (`Mode2D` / `Mode3D` / `Hybrid`), парсер и валидатор манифеста проекта `ProjectManifest` (`project.toml`), фиксированные наборы расписаний `EngineSet` и регистрацию типов в `AppTypeRegistry`.
  - `0.3` **Крейт `engine_runtime` и тестовый проект `empty_project`:** реализовать CLI-параметры (`--project`, `--headless`, `--window`, `--editor`), инициализацию `App` с `DefaultPlugins` (или `MinimalPlugins` в headless-режиме), загрузкой `project.toml` и созданием минимального проекта `engine/samples/empty_project`.
- **Критерии готовности (DoD):**
  - `engine/` собирается без изменения корневого `Cargo.toml` и крейтов в `crates/bevy_*`.
  - `ProjectManifest` корректно загружается, валидируется и покрыт unit-тестами; `EntityGuid` гарантирует уникальность и маппинг `UUID <-> Entity`.
  - `engine_runtime --headless --project samples/empty_project` стартует, проходит N кадров без ошибок и корректно завершается.
- **Способ проверки:**
  - `cargo check --manifest-path engine/Cargo.toml --workspace`
  - `cargo clippy --manifest-path engine/Cargo.toml --workspace --all-targets -- -D warnings`
  - `cargo test --manifest-path engine/Cargo.toml -p engine_core`
  - `cargo run --manifest-path engine/Cargo.toml -p engine_runtime -- --headless --project engine/samples/empty_project --max-frames 5`

---

### Этап 1 — Протокол, сериализация 2D/3D сцен и `ViewportTransport` (Вариант A)

- **Цель:** обеспечить полноценный цикл работы Engine Host: сериализацию 2D и 3D сцен, двухрежимный рендер вьюпорта (offscreen `<canvas>` и открепляемое нативное окно) и сетевой/IPC протокол управления миром.
- **Результат:** `engine_runtime --editor` поднимает BRP + WebSocket IPC, загружает/сохраняет `.level.ron` для 2D и 3D сцен и стримит кадры через `ViewportTransport`.
- **Зависимости:** Этап 0.
- **Задачи:**
  - `1.1` **Крейт `engine_protocol`:** определить версионированные структуры запросов/ответов редактора, событий мира (иерархия, выделение, логи, метрики FPS/кадра), формат бинарного фрейма вьюпорта (`width`, `height`, `format`, `frame_id`, буфер RGBA/сжатый кадр) и события ввода (`PointerMove`, `PointerButton`, `Wheel`, `Key`, `Resize`, `SetViewportMode`).
  - `1.2` **Крейт `engine_scene` и стартовые сэмплы 2D/3D:** реализовать сохранение и загрузку уровней `.level.ron` поверх `bevy_world_serialization` с сохранением `EntityGuid`, `Name`, `Transform`, `Visibility`, `ChildOf`/`Children` и версионированием формата; добавить фабрики 2D/3D примитивов (`Sprite`, `Camera2d`, `Mesh3d` куб/сфера/плоскость, `DirectionalLight`/`PointLight`, `Camera3d`) и минимальные сцены в `engine/samples/sandbox_3d` и `engine/samples/sandbox_2d`.
  - `1.3` **Крейт `engine_render` и `ViewportTransport`:** реализовать редакторские камеры (3D orbit/fly и 2D pan/zoom с переключением режима), процедурные сетки (`Grid3D` и `Grid2D`), профили камеры/фона и двойной транспорт вывода:
    - режим `Offscreen`: рендер в `RenderTarget::Image` с чтением через `GpuReadbackPlugin` и адаптивным троттлингом/ресайзом под размер панели UI;
    - режим `NativeWindow`: показ/скрытие нативного окна Bevy с тем же состоянием редакторской камеры (`Detach / Attach`).
  - `1.4` **Крейт `engine_editor_bridge`:** подключить `RemotePlugin` / `RemoteHttpPlugin` (BRP) с `registry.schema`, добавить кастомные BRP-методы (`engine.scene.load`, `engine.scene.save`, `engine.scene.new`, `engine.world.tree`, `engine.entity.spawn_preset`, `engine.viewport.set_mode`), поднять WebSocket IPC-сервер для высокочастотного обмена (кадры вьюпорта, пересланный ввод, поток логов и событий изменений).
- **Критерии готовности (DoD):**
  - Сцена 2D и сцена 3D сохраняются в `.level.ron`, перезагружаются в чистый `World` с сохранением всех `EntityGuid`, иерархии `ChildOf` и компонентов.
  - Offscreen-рендер формирует непустые буферы кадров в `RGBA8` для 2D и 3D сцен без падений при изменении разрешения.
  - Протокол переключения `Offscreen <-> NativeWindow` меняет режим работы вьюпорта без потери сцены и позиции камеры.
- **Способ проверки:**
  - `cargo test --manifest-path engine/Cargo.toml -p engine_protocol -p engine_scene -p engine_render -p engine_editor_bridge`
  - Интеграционный headless-тест round-trip загрузки/сохранения сцен `sandbox_3d` и `sandbox_2d` с проверкой совпадения `EntityGuid` и иерархии.
  - Smoke-тест `engine_runtime --editor` с проверкой JSON-RPC запросов `registry.schema` и `engine.world.tree` и получением тестового кадра по WebSocket.

---

### Этап 2 — MVP редактора на Tauri + React + TypeScript

- **Цель:** создать оболочку редактора на Tauri + React + TypeScript, подключённую к `engine_runtime --editor`, со встроенным `<canvas>`-вьюпортом, инспектором по рефлексии, деревом сцены и сохранением уровней.
- **Результат:** запускаемое десктопное приложение редактора с рабочим 2D/3D вьюпортом, World Outliner, Reflected Inspector, Console и Load/Save сцен.
- **Зависимости:** Этап 1.
- **Задачи:**
  - `2.1` **Каркас `engine/editor` (Tauri v2 + React + TS + Vite):** настроить `engine/editor/src-tauri` и `engine/editor/ui` (`pnpm`), реализовать в Tauri-бэкенде супервизор процесса `engine_runtime --editor` (запуск с выбранным проектом, проверка готовности портов, корректное завершение при выходе, перезапуск при падении), нативные диалоги открытия/сохранения и чтение метаданных проекта.
  - `2.2` **TS-клиент протокола и докинг-лейаут:** реализовать типизированный клиент BRP + WebSocket в `editor/ui`, базовую систему панелей (докинг/сплиты с сохранением раскладки в `localStorage`), верхний тулбар (`New/Open/Save Scene`, переключатель `2D / 3D`, статус подключения к Engine Host).
  - `2.3` **Панель Viewport (`<canvas>` + `Detach / Attach`):** реализовать рендер бинарного потока кадров из WebSocket на `<canvas>` (через `ImageData` / `WebGL2` текстуру с минимальной задержкой), автоматическую отправку `ResizeObserver` размеров, захват и пересылку событий мыши/колеса/клавиатуры для навигации 3D orbit/fly и 2D pan/zoom, а также кнопку `Detach / Attach` для переключения в нативное окно Bevy и обратно.
  - `2.4` **Панели `World Outliner` и `Console`:** отобразить иерархическое дерево сущностей (с поиском, видимостью, созданием пустых сущностей и 2D/3D пресетов, удалением, переименованием, drag-and-drop изменением родителя) и консоль логов Engine Host с фильтрацией по уровням (`INFO`/`WARN`/`ERROR`).
  - `2.5` **Панель `Inspector` на базе `registry.schema`:** реализовать динамическую генерацию полей компонентов по JSON Schema из BRP + специализированные редакторы для `Transform`, `Vec2`/`Vec3`, `Quat` (в градусах Эйлера), `Color`, `Name`, `Visibility`, `Sprite`, `StandardMaterial`, добавление/удаление зарегистрированных компонентов на сущность.
- **Критерии готовности (DoD):**
  - В окне редактора открываются `sandbox_3d` и `sandbox_2d`, видно живое изображение на `<canvas>`, камера плавно вращается/перемещается мышью и клавиатурой.
  - Кнопка `Detach` открывает нативное окно вьюпорта Bevy, `Attach` возвращает вывод обратно в `<canvas>`.
  - Изменения из Outliner и Inspector немедленно отражаются в Bevy-мире и сохраняются в `.level.ron` с последующим повторным открытием без потери данных.
- **Способ проверки:**
  - `cargo check --manifest-path engine/Cargo.toml --workspace`
  - `pnpm --dir engine/editor/ui typecheck && pnpm --dir engine/editor/ui build`
  - `cargo check --manifest-path engine/editor/src-tauri/Cargo.toml`
- **[Контрольная точка тестирования №1]:** остановка для ручной проверки пользователем в живом UI (открытие 2D и 3D сцен в Tauri-редакторе, навигация во вьюпорте, `Detach/Attach`, создание/редактирование сущностей и сохранение сцены).

---

### Этап 3 — Интерактивное редактирование: 2D/3D Picking, Gizmos, Undo/Redo и базовые Prefabs

- **Цель:** превратить редактор из просмотрщика в полноценный инструмент редактирования сцен с выделением кликом, 2D/3D гизмо, историей отмены/повтора и префабами.
- **Результат:** пользователь может кликать по 2D и 3D объектам во вьюпорте, перемещать/вращать/масштабировать их гизмо с привязкой к сетке, отменять действия через `Ctrl+Z`/`Ctrl+Y` и переиспользовать префабы.
- **Зависимости:** Этап 2.
- **Задачи:**
  - `3.1` **2D и 3D Picking + синхронизация выделения:** подключить `bevy_picking` (и корректный проброс виртуального указателя в `Offscreen`-режиме с учётом координат `<canvas>`) для 3D-мешей, 2D-спрайтов и вспомогательных иконок камер/источников света; добавить рамку/контур выделения и двустороннюю синхронизацию `Viewport <-> Outliner` (включая множественное выделение).
  - `3.2` **3D и 2D Transform Gizmos:** реализовать в `engine_render` и `engine_editor_bridge` интерактивные гизмо для режимов `Translate` (`W`), `Rotate` (`E`), `Scale` (`R`):
    - в 3D — 3 оси/плоскости, переключение `Local / World`, привязка к шагу (Snap);
    - в 2D — оси XY, поворот вокруг Z и ручки масштаба;
    - корректная работа обоих режимов как при взаимодействии через `<canvas>`, так и в откреплённом нативном окне.
  - `3.3` **Транзакционный стек `Undo / Redo`:** реализовать в `engine_editor_bridge` систему команд (`CreateEntity`, `DeleteEntity` с восстановлением поддерева и `EntityGuid`, `Reparent`, `SetComponentField`, `Add/RemoveComponent`) с объединением непрерывных изменений во время перетаскивания гизмо/слайдера в одну транзакцию и поддержкой `Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y` в React UI.
  - `3.4` **Префабы (`.prefab.ron`):** реализовать в `engine_scene` сохранение выбранного поддерева сущностей в `.prefab.ron`, спавн инстансов префаба с компонентом `PrefabInstance` (ссылка на ассет префаба + карта переопределений полей `overrides`), отображение изменённых полей в инспекторе и команды `Apply to Prefab` / `Revert Overrides`.
- **Критерии готовности (DoD):**
  - Клики по 2D-спрайтам и 3D-мешам во встроенном `<canvas>` точно выбирают соответствующую сущность.
  - Гизмо работают в обоих измерениях и не конфликтуют с навигацией камеры; единичный жест перетаскивания гизмо отменяется одним `Undo`.
  - Изменение исходного префаба обновляет непереопределённые поля его инстансов, сохраняя локальные `overrides`.
- **Способ проверки:**
  - Unit-тесты стека Undo/Redo (последовательность create -> mutate -> reparent -> delete -> undo -> redo) и тесты сериализации/мержа overrides префабов в `engine_scene` и `engine_editor_bridge`.
  - `pnpm --dir engine/editor/ui typecheck && pnpm --dir engine/editor/ui build`
- **[Контрольная точка тестирования №2]:** ручная проверка пользователем выделения кликом, гизмо в 2D/3D, Undo/Redo и работы с префабами в редакторе.

---

### Этап 4 — Ресурсы, Asset Registry, 2D/3D импорт и Content Browser

- **Цель:** построить управляемую систему ассетов с UUID-адресацией (аналог Content Browser + Asset Registry + DDC в UE), устойчивую к переименованию и перемещению файлов.
- **Результат:** Content Browser в редакторе с превью, поиском, импортом 2D/3D ресурсов, кэшированием DDC и безопасным рефакторингом путей ассетов.
- **Зависимости:** Этап 3.
- **Задачи:**
  - `4.1` **Крейт `engine_assets` — `.meta`/UUID, `AssetRegistry` и hot-reload:** реализовать формат sidecar-файлов `*.meta` (хранит `AssetUuid`, тип импортёра, параметры импорта, хеш источника), индекс `AssetRegistry` (поиск по UUID, пути, типу, тегам, обратный граф зависимостей), кастомный резолвер путей/UUID для `AssetServer` и реактивное обновление реестра через `file_watcher`.
  - `4.2` **Импортёры 2D и 3D контента:**
    - 3D: обвязка и настройки импорта `glTF`/`GLB` (масштаб, генерация нормалей/тангентов, извлечение под-ассетов мешей/материалов/анимаций);
    - 2D: настройки импорта изображений (`FilterMode` Nearest/Linear, sRGB, генерация `TextureAtlasLayout` по сетке/кадрам для спрайт-листов), базовый `TilemapAsset` (слои, тайлсет, метаданные тайлов).
  - `4.3` **DDC (`AssetProcessor`) и генерация миниатюр:** настроить локальный Derived Data Cache в `.cache/ddc` на базе `bevy_asset::AssetProcessor` (оптимизация и кэширование обработанных текстур/ассетов) и асинхронный offscreen-рендерер миниатюр (thumbnails) для 3D-моделей, материалов и 2D-спрайтов.
  - `4.4` **Панель `Content Browser` в редакторе:** реализовать дерево папок, сетку карточек с миниатюрами, поиск/фильтры по типам, импорт файлов (drag-and-drop из ОС / диалог), безопасное перемещение и переименование с автоматическим сохранением UUID, а также drag-and-drop ассетов прямо в Viewport (спавн модели/спрайта/префаба) и в поля `Handle<T>` в Inspector.
- **Критерии готовности (DoD):**
  - Все сцены и префабы хранят ссылки на ассеты через `AssetUuid`; перемещение или переименование `.glb`/`.png` через Content Browser не ломает уже сохранённые сцены.
  - Изменение исходной текстуры или `.glb` на диске автоматически обновляет её в открытом вьюпорте без перезапуска.
- **Способ проверки:**
  - Автотесты в `engine_assets`: индексация, обнаружение зависимостей, сценарий «создать сцену со ссылкой на ассет -> переместить файл ассета -> перезагрузить сцену без потери ссылки».
  - `cargo test --manifest-path engine/Cargo.toml -p engine_assets` и сборка UI.
- **[Контрольная точка тестирования №3]:** ручная проверка пользователем импорта 2D/3D ассетов, перетаскивания из Content Browser во вьюпорт и переименования файлов без поломки сцены.

---

### Этап 5 — Физика 2D/3D (`rapier2d` + `rapier3d`), Ввод (Enhanced Input) и Аудио (`kira`)

- **Цель:** внедрить три базовые игровые подсистемы — декларативный ввод, детерминированную 2D/3D физику и многоканальный пространственный звук — с полной интеграцией в рефлексию и редактор.
- **Результат:** крейты `engine_input`, `engine_physics` (3D и 2D) и `engine_audio` (поверх `kira`) с инспектором и визуальной отладкой в редакторе.
- **Зависимости:** Этап 4.
- **Задачи:**
  - `5.1` **Крейт `engine_input` (Enhanced Input):** реализовать ассет `InputMappingAsset` (`InputAction`, оси `Bool`/`Axis1D`/`Axis2D`/`Axis3D`, приоритетные `InputMappingContext`, триггеры `Pressed`/`Released`/`Hold`/`Tap`/`Chord`, модификаторы `Deadzone`/`Scale`/`Invert`), систему чтения `ActionState` в `Update`/`FixedUpdate`, сохранение пользовательских переназначений через `bevy_settings` и редактор биндингов в React UI.
  - `5.2` **Крейт `engine_physics` — общее ядро и 3D бэкенд (`rapier3d`):** реализовать общие ресурсы настройки мира (`Gravity`, `PhysicsTimestep`, `CollisionLayers`), компоненты `RigidBody3D` (`Dynamic`/`Static`/`Kinematic`), `Collider3D` (`Cuboid`, `Ball`, `Capsule`, `Cylinder`, `ConvexHull`, `TriMesh`, `Heightfield`), `PhysicsMaterial`, `TriggerVolume3D`, суставы, симуляцию в `FixedUpdate` с интерполяцией визуального `Transform`, `Observer`-события столкновений/триггеров, API `raycast`/`shapecast`, `CharacterController3D` (склоны, ступеньки) и debug-гизмо коллайдеров.
  - `5.3` **Крейт `engine_physics` — 2D бэкенд (`rapier2d`):** реализовать паритетный 2D-набор на том же контракте событий и слоёв: `RigidBody2D`, `Collider2D` (`Cuboid`, `Ball`, `Capsule`, `Segment`, `ConvexPolygon`, `Polyline`, `TilemapCollider`), 2D суставы, 2D `raycast`/`shapecast`, `CharacterController2D` (платформерный и top-down режимы с one-way платформами) и debug-гизмо 2D-коллайдеров.
  - `5.4` **Крейт `engine_audio` поверх `kira`:** спроектировать трейт `AudioBackend` (под будущий `firewheel`), реализовать `KiraAudioBackend`, ресурс микшера с шинами (`Master`, `SFX`, `Music`, `UI`, `Voice`) и базовыми эффектами (громкость, low-pass/reverb send), компоненты `AudioEmitter` (поддержка 2D и 3D координат, затухание по дистанции, pitch/volume рандомизация, стриминг длинных треков), `AudioListener` и предпрослушивание аудио-ассетов прямо из Content Browser.
- **Критерии готовности (DoD):**
  - В 3D и 2D работают падение тел, столкновения, триггер-зоны (`Observer`), raycast-запросы и базовое движение `CharacterController3D`/`CharacterController2D`; визуальная отладка показывает контуры коллайдеров.
  - События входа/выхода из контекстов ввода корректно разделяют управление редактора и игры.
  - Аудио воспроизводится через шины `kira`, изменение громкости шины в реальном времени влияет на активные 2D/3D источники.
- **Способ проверки:**
  - Headless unit/integration-тесты физики 2D и 3D (падение под гравитацией, отскок, попадание raycast, срабатывание триггера), тесты `engine_input` (триггеры/модификаторы/контексты) и тесты микшера `engine_audio` (в том числе mock/headless backend для CI без аудиокарты).
  - `cargo test --manifest-path engine/Cargo.toml -p engine_input -p engine_physics -p engine_audio`
- **[Контрольная точка тестирования №4]:** ручная проверка пользователем 2D/3D физики (кубы, шары, триггеры, debug-гизмо), настройки Input Actions и 2D/3D звука со сменой громкости шин в редакторе.

---

### Этап 6 — Play-In-Editor (PIE) и скриптинг на Rhai

- **Цель:** объединить все подсистемы в единый цикл создания игр прямо в редакторе — запускать сцену в режиме игры, откатывать её обратно и писать игровую логику на Rhai с горячей перезагрузкой.
- **Результат:** кнопка `Play / Pause / Step / Stop` в редакторе и полноценная система скриптинга на Rhai с доступом к ECS, физике, вводу, звуку и спавну префабов.
- **Зависимости:** Этап 5.
- **Задачи:**
  - `6.1` **Режим Play-In-Editor (PIE):** реализовать в `engine_editor_bridge` и `engine_scene` жизненный цикл `Edit -> Play -> Pause -> Step -> Stop`: снятие полного снимка сцены перед стартом симуляции, активация игровых систем (`Physics`, `Audio`, `Gameplay`, `Scripting`, игровой контекст `engine_input`, переключение на активную игровую камеру), блокировка/индикация изменений во время PIE и гарантированный откат мира к исходному снимку по нажатию `Stop`.
  - `6.2` **Крейт `engine_scripting` — `ScriptBackend` и рантайм Rhai:** спроектировать абстракцию `ScriptBackend`, реализовать `RhaiBackend` с настройкой песочницы (`max_operations`, лимиты стека/аллокаций для защиты от бесконечных циклов), кэшем скомпилированных AST и компонентом `ScriptComponent` (ссылка на `.rhai`-ассет + карта публичных сериализуемых свойств `ScriptProperties`, отображаемая и редактируемая в Inspector).
  - `6.3` **Мост `Rhai <-> ECS` через `bevy_reflect` и игровой API:** экспортировать в Rhai API сущности и мира (`transform`, чтение/запись отражённых компонентов через `AppTypeRegistry`, `input.action_pressed/axis_2d`, `physics.raycast/apply_impulse/move_character`, `audio.play`, `world.spawn_prefab/despawn`, `events.emit`), а также вызов lifecycle-функций скрипта (`on_start`, `on_update(dt)`, `on_fixed_update(dt)`, `on_collision(other)`, `on_trigger_enter(other)`).
  - `6.4` **Hot-reload `.rhai` и диагностика ошибок:** подключить перезагрузку AST при изменении `.rhai`-файлов на диске (с сохранением значений `ScriptProperties`), перехват ошибок парсинга/рантайма с точным указанием файла, строки и сущности в панели `Console` редактора.
  - `6.5` **Играбельные демо-проекты `sandbox_3d` и `sandbox_2d`:** наполнить оба сэмпла рабочим примером игры на Rhai (персонаж 3D с движением от 3-го/1-го лица, сбором предметов и звуком; 2D-платформер/top-down с коллизиями, спрайтом, аудио и триггерами) для комплексной проверки всей связки подсистем.
- **Критерии готовности (DoD):**
  - Вход в PIE и выход по `Stop` 10 раз подряд не оставляют «мусорных» сущностей и полностью восстанавливают исходные координаты и компоненты сцены.
  - Правка `.rhai`-скрипта в редакторе кода без перезапуска редактора обновляет логику при следующем запуске PIE (или на лету), а синтаксическая ошибка корректно отлавливается и выводится в Console без падения процесса.
- **Способ проверки:**
  - Integration-тесты `engine_scripting` (исполнение Rhai-хуков, чтение/мутация отражённого компонента, защита песочницы от бесконечного цикла `while true {}`, hot-reload).
  - Тест цикла PIE (snapshot -> шаг симуляции с физикой/спавном -> restore -> побайтовая/компонентная проверка идентичности исходной сцены).
  - `cargo test --manifest-path engine/Cargo.toml -p engine_scripting -p engine_editor_bridge`
- **[Контрольная точка тестирования №5]:** ручная проверка пользователем запуска `sandbox_3d` и `sandbox_2d` в режиме PIE, управления персонажем, редактирования параметров `ScriptComponent` в инспекторе и live-правки `.rhai`-скриптов.

---

### Этап 7 — Управление проектами, Cooking, упаковка и экспорт игр (`engine_build`)

- **Цель:** замкнуть производственный цикл движка от создания нового проекта по шаблону до сборки автономного исполняемого пакета игры для распространения.
- **Результат:** Project Hub в редакторе, облегчённый `engine_player`, упаковщик `.pak` и система `engine_build` для экспорта 2D и 3D игр.
- **Зависимости:** Этап 6.
- **Статус:** `7.1`–`7.4` реализованы. Экспорт через `engine_build` и [панель Build & Export](README.md#экспорт-игры) готов к ручной проверке (контрольная точка №6). Экспорт обоих sandbox-проектов и шаблонов 2D/3D с запуском [автономного плеера](engine/crates/engine_player/README.md) проверен в headless-режиме.
- **Задачи:**
  - `7.1` **Project Hub, шаблоны `engine/templates/` и `Project Settings`:** реализовать стартовый экран Tauri-редактора (список недавних проектов, создание нового проекта из шаблонов `template_2d`, `template_3d`, `template_hybrid`), а также окно `Project Settings` (стартовая сцена, режим `2D`/`3D`/`Hybrid`, профили рендера, слои физики, input mappings, параметры аудиошин).
  - `7.2` **Крейт `engine_player` и архивы `.pak`:** реализовать минимальный runtime-бинарник игры без зависимостей от `engine_editor_bridge` и `bevy_remote`; добавить в `engine_assets` кастомный `AssetReader` для индексного формата `.pak` (быстрое чтение по смещению, опциональное сжатие, проверка целостности).
  - `7.3` **Крейт `engine_build` (Cooking & Packaging):** реализовать CLI и библиотечный API сборки проекта:
    1. построение полного графа достижимости ассетов от стартовой сцены и скриптов (отсечение неиспользуемых файлов);
    2. прогон cooking-конвейера через `AssetProcessor` (подготовка текстур/ассетов, компиляция и синтаксическая проверка всех `.rhai`-скриптов);
    3. упаковка данных в `game.pak` и формирование выходного каталога с бинарником `engine_player` и конфигами для целевой платформы.
  - `7.4` **Панель `Build & Export` в редакторе:** добавить UI настройки профиля сборки (`Debug`/`Release`), выбора выходной папки, отображения прогресса cooking/упаковки, логов ошибок и кнопки `Build & Run` для немедленного запуска собранной игры.
- **Критерии готовности (DoD):**
  - Созданный с нуля проект из шаблона (как 2D, так и 3D) успешно экспортируется в отдельную директорию и запускается без исходного кода движка и без редактора.
  - В итоговом `game.pak` присутствуют все зависимости сцены и отсутствуют заведомо неиспользуемые тестовые ассеты.
- **Способ проверки:**
  - Интеграционный тест `engine_build`: экспорт `sandbox_3d` и `sandbox_2d` во временную директорию, проверка содержимого `.pak` и headless-запуск собранного `engine_player` из выходной папки.
  - `cargo test --manifest-path engine/Cargo.toml -p engine_build`
  - `cargo test --manifest-path engine/editor/src-tauri/Cargo.toml --lib hub_project_exports_with_live_diagnostics -- --ignored` — создание проекта из шаблона через бэкенд Project Hub, экспорт с журналом и запуск после удаления исходного проекта.
- **[Контрольная точка тестирования №6]:** ручная проверка пользователем создания нового проекта через Project Hub, настройки `Project Settings`, экспорта игры и запуска готового standalone-бинарника.

---

### Этап 8 — Инструменты авторов контента (2D Tilemap/Sprites, 3D Animation, Material Graph, Profiler)

- **Цель:** приблизить рабочие процессы создания контента к стандартам современных редакторов (Unreal / Godot / Unity) как в 2D, так и в 3D.
- **Результат:** встроенные инструменты для 2D тайлмапов и покадровых анимаций, 3D графов анимации, визуального редактора материалов (WESL) и профилирования производительности.
- **Зависимости:** Этап 7.
- **Статус:** `8.1` реализован и проверен headless-тестами: сохранение карты обновляет тайлы и коллайдеры Rapier; клипы переключаются в PIE и сбрасываются при `Stop`. Для ручной проверки есть [сцена и инструкция](README.md#тайлмапы-и-спрайт-анимация). В `8.2` реализованы просмотр скелета и каналов glTF, редактирование состояний, весов и событий, воспроизведение через `bevy_animation` с привязкой к SFX и Rhai. Headless-тест проверяет позу кости, переход, смешивание 25/75 и события в PIE. [Сцена и инструкция для ручной проверки](README.md#граф-3d-анимации).
- **Задачи:**
  - `8.1` **Инструменты 2D-контента (`Tilemap` + `Sprite Animation`):** реализовать в `engine_render`/`engine_scene`/`editor/ui` редактор `Tilemap` (слои тайлов, кисть/заливка/ластик/прямоугольник, авто-генерация коллайдеров `rapier2d` по слоям) и редактор 2D покадровых клипов анимации на базе `TextureAtlasLayout` со стейт-машиной переходов.
  - `8.2` **Инструменты 3D-анимации (`bevy_animation`):** добавить в редактор просмотрщик иерархии костей/скелетов, инспектор `AnimationClip` и визуальный редактор `AnimationGraph` (состояния, blend-узлы, таймлайн событий анимации `AnimationEvent` с привязкой к звуку и Rhai-хукам).
  - `8.3` **Нодовый `Material Graph` -> WESL:** реализовать в React/TS визуальный редактор узлов материала (PBR-выходы `BaseColor`/`Roughness`/`Metallic`/`Normal`/`Emissive` для 3D и Sprite/Unlit/Mask выходы для 2D, текстурные семплеры, математика, UV, время), компилятор графа в чистый `WESL`-шейдер и динамическую регистрацию `ExtendedMaterial`/`Material2d` с live-превью.
    - Реализовано для 3D-примитивов, 2D-примитивов и спрайтов: узлы и связи в инспекторе, валидация, текстуры по UUID, генерация WESL и обновление материала во вьюпорте. Граф сохраняется в сценах и префабах. [Инструкция для ручной проверки](README.md#граф-материалов).
  - `8.4` **Профилировщик и графические профили:** реализовать в редакторе панель `Profiler` (время систем, Main/Render thread frame time, число draw calls, сущностей, память ассетов через `bevy_diagnostic`/`schedule_data`) и настраиваемые графические пресеты (`Low`/`Medium`/`High`/`Ultra`: тени, TAA/SMAA, SSAO, SSR, Bloom, Volumetric Fog, режимы отладки вьюпорта `Unlit`/`Wireframe`/`Normals`/`Depth`).
    - Реализовано: замеры через `bevy_diagnostic` и трассировку систем и проходов Bevy, выбор профиля проекта и его предпросмотр, диагностические буферы камеры редактора. [Инструкция для ручной проверки](README.md#профилировщик-и-графика).
- **Критерии готовности (DoD):**
  - В 2D-сцене можно нарисовать тайлмап, настроить коллизию и проиграть спрайт-анимацию в PIE.
  - В 3D-сцене проигрывается `AnimationGraph` с переходами между клипами и срабатыванием событий на ключевых кадрах.
  - Граф материала компилируется в валидный WESL-шейдер без ошибок `wgpu` и обновляет объект во вьюпорте в реальном времени.
  - Profiler измеряет рабочую сцену; профили качества применяются в редакторе и standalone, а диагностический режим вьюпорта не переносится в PIE.
- **Способ проверки:**
  - `8.1`: `cargo test --manifest-path engine/Cargo.toml -p engine_editor_bridge --test assets_smoke --test pie_smoke` и `pnpm --dir engine/editor/ui test` (Node.js 24).
  - `8.2`: `cargo test --manifest-path engine/Cargo.toml -p engine_editor_bridge --test pie_smoke gltf_blend_graph` (реальный glTF, без GPU и звукового устройства); `pnpm --dir engine/editor/ui test`.
  - Unit-тесты кодогенерации `Material Graph -> WESL` (валидация графов, обнаружение циклов, проверка сгенерированного кода).
  - `8.3`: `cargo test --manifest-path engine/Cargo.toml -p engine_scene --lib material_graph -- --include-ignored` — сохранение графа и GPU-тест перерисовки PBR, Mask и Sprite без окна (нужен графический адаптер).
  - `8.4`: `cargo test --manifest-path engine/Cargo.toml -p engine_runtime --test render_tools -- --ignored` — метрики и переключение режимов на GPU без окна; `cargo test --manifest-path engine/Cargo.toml -p engine_render --lib` — загрузка и завершение захвата без GPU.
  - Тесты загрузки и автогенерации коллайдеров тайлмапов; тесты трансляции `AnimationGraph`.
- **[Контрольная точка тестирования №7]:** ручная проверка пользователем рисования тайлмапа, настройки материала через нодовый граф, 3D/2D анимаций и панели профайлера.

---

### Этап 9 — Расширяемость, визуальный скриптинг и DSP-граф звука (`firewheel`)

- **Цель:** открыть архитектуру движка для сторонних расширений, добавить визуальный скриптинг (ориентир Blueprints) поверх Rhai и вывести аудио-систему на уровень нодового DSP-графа (ориентир MetaSounds).
- **Результат:** SDK плагинов движка и UI, редактор визуального скриптинга (компилируемый в Rhai) и бэкенд `firewheel` в `engine_audio`.
- **Зависимости:** Этап 8.
- **Статус:** `9.1` — [проектный плагин и вкладка редактора](README.md#проектный-плагин-на-rust). `9.2` — редактор графа, компиляция в Rhai, привязка диагностик к узлам и hot reload в PIE. `9.3` — Firewheel подключён к Editor Host и плееру, редактор сохраняет и загружает `.agraph.ron`, параметры изменяют работающий DSP-граф. Рендер буфера, зоны и окклюзия покрыты headless-тестами. **Следующий шаг — контрольная точка №8:** [ручная проверка в редакторе и прослушивание на устройстве](README.md#визуальный-скриптинг-и-аудиографы).
- **Задачи:**
  - `9.1` **SDK расширения движка и UI:** оформить публичный контракт `EnginePlugin` (регистрация компонентов/систем, кастомных импортёров ассетов, BRP-методов и функций для Rhai), механизм подключения расширений из игровых проектов (`rust_game/` Cargo-крейт проекта), а также API регистрации кастомных вкладок и инспектор-виджетов в React UI на базе JSON Schema; создать эталонный пример плагина.
  - `9.2` **Визуальный скриптинг (Node Graph -> Rhai):** реализовать в React редактор потоковых и событийных графов (`OnStart`, `OnUpdate`, ветвления, циклы, переменные, вызовы физики/звука/анимации), компилирующий граф в читаемый `.rhai`-файл с маппингом узлов на строки для подсветки ошибок и отладки.
  - `9.3` **Бэкенд `firewheel` и нодовый аудио-граф в `engine_audio`:** реализовать `FirewheelAudioBackend` за существующим трейтом `AudioBackend`, добавить граф DSP-узлов (генераторы, микшеры, фильтры, delay/reverb, рандомизаторы, параметры от геймплея), редактор аудио-графа в UI, реверберационные зоны (Reverb Volumes) и простую окклюзию звука через физические лучи.
- **Критерии готовности (DoD):**
  - Внешний игровой плагин на Rust добавляет свой компонент и кастомную панель редактора без модификации ядра движка.
  - Визуальный граф компилируется в рабочий `.rhai` и выполняет игровую логику в PIE так же, как текстовый скрипт.
  - `engine_audio` переключается между `kira` и `firewheel` через конфигурацию, а параметры из игры в реальном времени модулируют DSP-граф.
- **Способ проверки:**
  - `9.1`: `cargo test --manifest-path engine/Cargo.toml -p plugin_demo --features host,player --test project_plugin` — изменить компонент через BRP, сохранить сцену, загрузить её и пользовательский ассет в плеере из `.pak`, вызвать функцию плагина из Rhai. `pnpm --dir engine/editor/ui test` — отображение ответов по схеме вкладки.
  - `9.2`: `cargo test --manifest-path engine/Cargo.toml -p engine_scripting --test visual_script_integration -p engine_editor_bridge --test vscript_smoke` — выполнение сгенерированного скрипта, диагностика узлов и повторная загрузка через BRP.
  - `9.3`: `cargo test --manifest-path engine/Cargo.toml -p engine_audio --test firewheel_graph -p engine_editor_bridge --lib` — изменение параметра и уровня шины в стереобуфере, физическая преграда и зона слушателя, сохранение/загрузка и предпросмотр в BRP. `pnpm --dir engine/editor/ui test` — узлы, соединения и проверка графов редактора.
- **[Контрольная точка тестирования №8]:** ручная проверка пользователем сборки мини-логики на визуальном графе, звукового DSP-графа и подключения пользовательского плагина.

---

### Этап 10 — Долгосрочный AAA/Unreal-вектор

- **Цель:** последовательно наращивать высокоуровневые возможности движка, приближающие его к возможностям Unreal Engine в части графики, больших миров, ИИ, VFX и сети.
- **Результат:** модульный набор продвинутых подсистем, подключаемых по мере готовности и необходимости проектов.
- **Зависимости:** Этап 9 (подзадачи внутри этапа могут выполняться итеративно в выбранном пользователем приоритете).
- **Статус:** `10.1` — реализован изолированный крейт `engine_vfx` (`EngineVfxPlugin`) с GPU compute-симуляцией и инстансинг-рендерингом частиц (3D/2D билборды, 64-точечные LUT кривых размера/скорости/градиента цвета, турбулентность, вихрь, столкновения с плоскостями и коллайдерами сцены), 2D-освещением (`PointLight2d`, `SpotLight2d`, `DirectionalLight2d`, `NormalMap2d` G-buffer, мягкие SDF 2D-тени `ShadowCaster2d`), версионированным форматом `.vfx.ron` + `.b9meta`/UUID, настройками `[vfx]` в `project.toml`, достижимостью в `engine_build`, поддержкой `engine_player` и редактором VFX в UI ([ручная проверка](README.md#vfx--gpu-частицы-и-2d-освещение)).
- **Задачи:**
  - `10.1` **VFX / GPU-частицы (ориентир Niagara) и 2D-освещение:** система эмиттеров и модулей частиц на GPU (compute-буферы в `bevy_render`) с кривыми по времени жизни, столкновениями и редактором эффектов; для 2D — система 2D-светильников, карт нормалей и мягких 2D-теней.
  - `10.2` **Навигация и ИИ (2D и 3D):** генерация NavMesh (для 3D-геометрии и 2D-тайлмапов/полигонов), поиск пути A*/crowd avoidance и базовый фреймворк State Tree / Behavior Tree с отладчиком активных состояний в PIE.
    - Готово: `engine_navigation`, `.nav.ron`, `NavSurface` и A*, `NavAgent` с фиксированным шагом и локальным обходом соседей, `.btree.ron` с `Sequence`, `Selector`, `MoveTo`, `Wait`. В PIE инспектор показывает путь к активному узлу; Pause/Step/Stop и обе [демосцены](README.md#навигация-поверхности-2d-и-3d) проверяются headless, патрули проходят полный цикл из `.pak`.
  - `10.3` **Большие миры, ландшафт и фолиаж:** поддержка под-уровней (`Sublevels`), пространственная сетка стриминга (ориентир World Partition), сдвиг начала координат (Floating Origin), редактор ландшафта на картах высот (`Terrain` + кисти скульптинга/покраски слоёв + `Heightfield` в `rapier3d`) и инстансинг растительности (Foliage).
    - Готово (полностью):
      - Подуровни и стриминг (`engine_world`, `.partition.ron` с опциональным `f64`-смещением `origin` на ячейку, загрузка/выгрузка `.level.ron` вокруг `StreamingSource`) и **Floating Origin** (`FloatingOrigin`, `WorldOrigin` в `f64`, `OriginPinned`, `OriginShifted`, синхронный сдвиг 2D/3D Rapier, мировых GPU-частиц `engine_vfx`, редакторской камеры в PIE и телеметрия **Floating origin** в инспекторе). [Демосцены стриминга и Floating Origin](README.md#стриминг-подуровней).
      - Ландшафт и фолиаж (`engine_terrain`, `[terrain]` в `project.toml`, версионированные `.terrain.ron` и `.foliage.ron` + `.b9meta`/UUID): чанкованная генерация мешей ландшафта с бесшовными нормалями, 4-слойный PBR splatmap-шейдер (`terrain.wesl`, Forward/Deferred) с проекцией кольца кисти, синхронизация статического `Collider3D::Heightfield` в `rapier3d` (включая совместимость с Floating Origin), интерактивные кисти во вьюпорте (`Raise`/`Lower`/`Smooth`/`Flatten`/`Noise`/`PaintLayer`, Undo/Redo, частичная пересборка грязных чанков) и GPU-инстансинг растительности (`Foliage` + `foliage.wesl` с ветровым покачиванием, `MeshTag`-вариацией цвета, процедурными мешами `GrassClump`/`Bush`/`StylizedTree`/`Rock` и кастомными `.glb`/`.gltf`, пространственными кластерами для O(clusters) distance culling, кистью `Paint`/`Erase`, процедурным scatter и авто-resnap к ландшафту). [Демосцена ландшафта и фолиажа](README.md#ландшафт-и-фолиаж). Следующий шаг — `10.4` (Next-gen рендеринг `meshlet`/`solari`, zero-copy viewport, `engine_net`).
  - `10.4` **Next-gen рендеринг, zero-copy viewport и сеть:** интеграция экспериментальных `bevy_pbr::experimental::meshlet` (ориентир Nanite) и `bevy_solari` (ориентир Lumen) как профилей рендера на поддерживаемом железе; апгрейд `ViewportTransport` до zero-copy GPU texture sharing (DMABUF / DXGI Shared Handle / IOSurface) при сохранении offscreen fallback; подсистема сетевой репликации `engine_net` (client/server, снапшоты состояния, RPC, prediction).
    - Готово (сеть — `engine_net`): изолированный крейт `engine_net` (`EngineNetPlugin`), `[networking]` в `project.toml`, версионированный профиль `.net.ron` (`NetConfigAsset`) + `.b9meta`/UUID, детерминированный бинарный wire-кодек с BLAKE3-контрольной суммой и MTU-фрагментацией, надёжность (32-битный selective ACK, RFC-6298 RTT/RTO, каналы `Unreliable`/`ReliableOrdered`/`ReliableUnordered`), плагируемый транспорт (`UdpNetTransport`, `MemoryNetTransport`, детерминированный `ConditionedTransport` с задержкой/джиттером/потерями/дублированием), снапшоты мира с дельта-компрессией от baseline и пространственным interest management (2D/3D `relevancy_radius` с гистерезисом), интерполяция удалённых сущностей (`SnapshotInterpolationBuffer`), клиентское предсказание и серверная реконсиляция (`PredictedController` + `PredictionSmoothing`), RPC с проверкой прав (`AnyClient`/`OwnerOnly`/`ServerOnly`) и rate-limit, мост Rhai (`net.*` + `on_rpc`), совместимость с `FloatingOrigin`, CLI-флаги `--net-role`/`--net-bind`/`--net-connect` в `engine_player`, BRP/PIE-интеграция с симулируемыми loopback-клиентами, редакторские гизмо владения/релевантности и панель **Networking & Replication** в Inspector. [Демосцена сетевой репликации](README.md#сетевая-репликация-и-мультиплеер). Следующий шаг в `10.4` — профили next-gen рендеринга (`meshlet`/`solari`, для `meshlet` потребуются offline-зависимости `lz4_flex 0.13`, `meshopt`, `metis`) и zero-copy `ViewportTransport`.
- **Критерии готовности (DoD):**
  - Каждая подсистема этапа имеет изолированный крейт/плагин, ассет-формат с `.meta`/UUID, редакторскую визуализацию/инспектор и включается через `ProjectManifest`.
  - Введение фич Этапа 10 не ломает базовые 2D/3D проекты и сборку `engine_player`.
- **Способ проверки:**
  - `10.1`: `cargo test --manifest-path engine/Cargo.toml -p engine_vfx --test vfx_integration -p engine_editor_bridge --test vfx_smoke -p engine_build --test vfx_reachability -p engine_player --test packaged_game`, GPU-тесты `cargo test --manifest-path engine/Cargo.toml -p engine_vfx --test vfx_gpu -- --ignored --test-threads=1`, бенчмарк `cargo bench --manifest-path engine/Cargo.toml -p engine_vfx --bench vfx_perf` и `pnpm --dir engine/editor/ui test`.
  - Выделенные бенчмарки производительности (число частиц, скорость генерации NavMesh, стриминг чанков мира, время кадра с `meshlet`/`solari`) и интеграционные тесты каждой подсистемы.
  - `10.2`: `cargo test --manifest-path engine/Cargo.toml -p engine_navigation --lib --test routes -p engine_player --test packaged_game -p engine_build --test nav_reachability`; `cargo test --manifest-path engine/Cargo.toml -p engine_editor_bridge --test pie_smoke navigation_patrol`; `cargo bench --manifest-path engine/Cargo.toml -p engine_navigation --bench nav_bake` (128×128 ячеек).
  - `10.3` (подуровни и Floating Origin): `cargo test --manifest-path engine/Cargo.toml -p engine_world -p engine_physics --lib --test floating_origin -p engine_vfx --test vfx_integration -p engine_scene --test scene_roundtrip -p engine_editor_bridge --test pie_smoke -p engine_player --test packaged_game -p engine_build --test partition_reachability` и `pnpm --dir engine/editor/ui test` — валидация сетки и `f64`-смещений ячеек, конфликты GUID, сдвиг начала координат на дистанциях >100 км, 2D/3D Rapier (контакты, лучи, суставы, контроллер персонажа), VFX `VfxOriginShift`, переход через границу ячейки и удалённый чанк `X = 1000` из `.pak`, Pause/Step/Stop и BRP-телеметрия в PIE, достижимость при экспорте.
    `cargo bench --manifest-path engine/Cargo.toml -p engine_world --bench sublevel_cycle --bench origin_shift` — стоимость загрузки/выгрузки 256 сущностей ячейки и 100 сдвигов Floating Origin по 4096 корням (256 3D-тел).
  - `10.3` (ландшафт и фолиаж): `cargo test --manifest-path engine/Cargo.toml -p engine_terrain --test terrain_integration -p engine_build --test terrain_reachability -p engine_editor_bridge --test terrain_smoke -p engine_player --test packaged_game terrain_heightfield_and_foliage_load_and_collide_from_pak`, GPU-тест `cargo test --manifest-path engine/Cargo.toml -p engine_terrain --test terrain_gpu -- --ignored --test-threads=1`, бенчмарк `cargo bench --manifest-path engine/Cargo.toml -p engine_terrain --bench terrain_perf` и `pnpm --dir engine/editor/ui test` — точное совпадение асимметричного меша, CPU-лучей и `rapier3d` `Heightfield`, кисти скульптинга/покраски и бесшовные нормали чанков, scatter с `min_spacing` и фильтром слоёв, resnap, distance culling кластеров, падение тела на `Heightfield` + сдвиг Floating Origin, загрузка и коллизии из `.pak`, достижимость текстур и `.glb` в `engine_build`.
  - `10.4` (сеть — `engine_net`): `cargo test --manifest-path engine/Cargo.toml -p engine_net --test net_integration -p engine_build --test net_reachability -p engine_editor_bridge --test net_smoke -p engine_player --test packaged_game network_server_and_client_replicate_from_pak`, бенчмарк `cargo bench --manifest-path engine/Cargo.toml -p engine_net --bench net_perf`, `cargo test --manifest-path engine/editor/src-tauri/Cargo.toml --lib project::settings` и `pnpm --dir engine/editor/ui test` — бинарный кодек и фрагментация MTU, надёжная упорядоченная доставка при 25% потерь + джиттере/дубликатах, дельта-снапшоты и spatial interest management (2D/3D), предсказание и серверная реконсиляция при 80 мс RTT + 12% потерь, проверка прав RPC (`OwnerOnly`/`ServerOnly`), реальный UDP loopback из `game.pak`, совместимость с `FloatingOrigin`, BRP/PIE loopback-клиенты и 5 циклов Play/Stop без утечек.

---

## 4. Регламент выполнения на Этапе 3

1. **Ветвление:** вся разработка ведётся исключительно в ветке `dev`. Слияние `dev` в `main` никогда не выполняется автоматически — его делает только пользователь.
2. **Проверка состояния перед работой:** перед началом каждой задачи проверяются `git status` и текущая ветка (`dev`).
3. **Малые итеративные шаги:** задачи (`0.1`, `0.2`, ...) выполняются строго по порядку. После каждого завершённого изменения:
   - даётся краткое описание того, что именно изменено;
   - запускаются профильные проверки (`cargo check`, `cargo clippy -- -D warnings`, `cargo test`, а для UI — `pnpm typecheck`, `pnpm build` и тесты);
   - оформляется один осмысленный commit в `dev` и выполняется `git push origin dev`;
   - сообщается хеш коммита и результат `push`.
4. **Контрольные точки тестирования:** после завершения соответствующих этапов (см. контрольные точки №1–№8) разработка приостанавливается, подробно описывается готовая функциональность и шаги для ручной проверки пользователем. Продолжение по плану происходит после получения результатов тестов и исправления выявленных проблем.
