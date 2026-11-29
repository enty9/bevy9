# engine_player

Плеер читает `project.toml` и `game.pak` **из каталога исполняемого файла**, независимо от рабочего каталога. Чтобы открыть другой пакет, передайте `--package <каталог>`. По умолчанию игра открывается в окне; `--headless --max-frames 5` запускает пять кадров симуляции без окна, GPU и аудиоустройства.

### Проверка на шаблоне

Из корня репозитория (Linux/macOS):

```sh
game=$(mktemp -d)
cargo build --manifest-path engine/Cargo.toml -p engine_player
cp engine/target/debug/engine_player engine/templates/template_3d/project.toml "$game/"
cargo run --manifest-path engine/Cargo.toml -p engine_assets --example pack_files -- \
  engine/templates/template_3d "$game/game.pak" scenes/main.level.ron
"$game/engine_player" --headless --max-frames 5
```

Для запуска в окне уберите `--headless --max-frames 5`. В дистрибутиве нужны только бинарник под целевую платформу, манифест и архив. Пакеты с игровыми скриптами и input mapping проверяются на `sandbox_2d` и `sandbox_3d` командой `cargo test --manifest-path engine/Cargo.toml -p engine_player --test packaged_game`.

### Контракт с упаковщиком

- `engine_assets::pak::PakWriter` принимает файлы в лексикографическом порядке ключей. Ключ — путь относительно корня проекта с разделителем `/`, например `scenes/main.level.ron` или `assets/scripts/player.rhai`. `pack_files` — пример записи явно перечисленных файлов; автоматический выбор зависимостей и cooking относятся к этапу 7.3.
- Сцена берётся из `project.startup_scene`. Источник ассетов Bevy смонтирован под `project.assets_dir`; путь `project.input_mapping` задаётся относительно него. Для UUID-ссылок рядом с ассетами включайте соответствующие `.b9meta`, сохраняя их UUID и настройки импорта. Файлы Bevy `.meta` и внешние зависимости glTF сохраняют свои относительные пути.
- Формат v1: сигнатура `B9PAK\x01\r\n`, блоки данных, JSON-индекс, длина индекса (`u64` little-endian) и его BLAKE3 (32 байта). Индекс содержит путь, смещение, размеры, способ хранения и BLAKE3 хранимого блока. При чтении проверяется только нужный блок; сжатие zlib применяется, если оно уменьшает размер. Пределы v1: 65 536 файлов, 256 МиБ на файл и 16 МиБ на индекс.
- Bevy и `uuid://` читают из архива напрямую. Для API, которым нужен обычный файл (например, потоковое аудио), плеер создаёт временную копию по первому обращению и удаляет её при завершении. Каталог игры остаётся доступным только для чтения; сканирование исходного проекта и hot reload не требуются.
