# Общая база данных пакетов через GitHub

Это руководство описывает, как создать и поддерживать **общую базу данных пакетов Nexa** на GitHub. Такая БД позволяет любому разработчику опубликовать свой пакет, а пользователям на любых ПК — находить и устанавливать его через `nexa install`.

---

## Содержание

1. [Принцип работы](#принцип-работы)
2. [Структура репозитория-БД](#структура-репозитория-БД)
3. [Как индекс (index.json) работает как БД](#как-индекс-работает-как-БД)
4. [Пошаговый запуск](#пошаговый-запуск)
5. [Автоматизация через GitHub Actions](#автоматизация-через-github-actions)
6. [Как пользователь подключается](#как-пользователь-подключается)
7. [Пример готовой БД](#пример-готовой-БД)
8. [Безопасность и TUF](#безопасность-и-tuf)

---

## Принцип работы

Nexa не требует центрального сервера с API. Любая папка с файлами по HTTPS — это уже репозиторий пакетов. "Общая БД" — это просто GitHub-репозиторий, в котором:

1. Каждый разработчик кладёт свой `package.toml` + `flake.nix` в папку `packages/<vendor>/<package>/`
2. Скрипт `scripts/generate-index.py` обходит все `package.toml` и строит `index.json` — единый индекс всех пакетов
3. Пользователь подключается к этому репозиторию одной командой и получает доступ ко всем пакетам сразу

```
Разработчики ─── PR ───▶ GitHub (пакеты + index.json) ───▶ nexa sync ───▶ nexa install
                                                                     ▲
                                                              Пользователи на любых ПК
```

---

## Структура репозитория-БД

```
nexa-linux/packages/                     # GitHub-репозиторий — общая БД пакетов
├── repository.json                      # Дескриптор репозитория (id, каналы, ключи)
├── packages/                            # Здесь хранятся все пакеты от всех разработчиков
│   ├── alice/
│   │   └── hello/
│   │       ├── package.toml             # Манифест пакета
│   │       └── flake.nix                # Инструкция сборки через Nix
│   ├── bob/
│   │   └── web-server/
│   │       ├── package.toml
│   │       └── flake.nix
│   └── charlie/
│       └── editor/
│           ├── package.toml
│           └── flake.nix
├── stable/                              # Канал стабильных пакетов
│   ├── index.json                       # ← ГЛАВНАЯ БД: индекс всех пакетов в stable
│   ├── alice/
│   │   └── hello/
│   │       └── 1.0.0/
│   │           └── package.toml         # Опубликованная копия манифеста
│   └── bob/
│       └── web-server/
│           └── 2.3.1/
│               └── package.toml
├── testing/                             # Канал тестовых пакетов
│   ├── index.json                       # ← Индекс тестовых пакетов
│   └── charlie/
│       └── editor/
│           └── 0.5.0/
│               └── package.toml
└── metadata/                            # TUF ключи доверия (root, targets, snapshot, timestamp)
    ├── root.json
    ├── targets.json
    ├── snapshot.json
    └── timestamp.json
```

---

## Как индекс (index.json) работает как БД

`index.json` — это и есть "база данных" пакетов. Она содержит одну запись на каждую версию каждого пакета:

```json
{
  "format": 1,
  "repository": "nexa-linux",
  "channel": "stable",
  "generated_at": "2026-12-10T07:27:53Z",
  "packages": [
    {
      "id": "alice.hello",
      "version": "1.0.0",
      "systems": ["x86_64-linux", "aarch64-linux"],
      "manifest_sha256": "sha256:a958d030...",
      "manifest_path": "stable/alice/hello/1.0.0/package.toml",
      "summary": "A friendly greeting program by Alice",
      "maintainer": "Alice <alice@example.com>",
      "license": "MIT",
      "homepage": "https://github.com/alice/hello",
      "backend": "nix",
      "flake": "github:alice/hello/a1b2c3d4e5f6...",
      "attribute": "hello"
    },
    {
      "id": "bob.web-server",
      "version": "2.3.1",
      "systems": ["x86_64-linux"],
      "manifest_sha256": "sha256:19f4c0bb...",
      "manifest_path": "stable/bob/web-server/2.3.1/package.toml",
      "summary": "A small web server written in Rust by Bob",
      ...
    }
  ],
  "signature": { "keyid": "...", "signature": "..." }
}
```

Когда пользователь делает `nexa search` или `nexa install`, Nexa:
1. Скачивает `index.json` из канала (stable/testing)
2. Ищет пакет по `id` в этом индексе
3. Проверяет подпись (TUF цепочка доверия)
4. Скачивает `package.toml` по `manifest_path` и сверяет дайджест
5. Собирает пакет через Nix по `flake` + `attribute`

---

## Пошаговый запуск

### Шаг 1 — Создайте репозиторий на GitHub

Создайте публичный репозиторий, например `https://github.com/ваша-организация/packages`.

### Шаг 2 — Добавьте файлы репозитория

Скопируйте в репозиторий:
- `repository.json` — дескриптор
- `scripts/generate-index.py` — скрипт генерации индекса
- `.github/workflows/build-package-db.yml` — CI workflow

### Шаг 3 — Разработчики добавляют пакеты

Каждый разработчик делает форк, добавляет свою папку:
```
packages/<имя-разработчика>/<имя-пакета>/
  package.toml
  flake.nix
```

и отправляет Pull Request.

### Шаг 4 — Индекс пересобирается автоматически

При каждом слиянии PR в main срабатывает GitHub Actions workflow:
1. Запускает `scripts/generate-index.py`
2. Собирает все `package.toml` в один `stable/index.json` и `testing/index.json`
3. Коммитит обновлённый индекс обратно в репозиторий

### Шаг 5 — Пользователи подключаются

```bash
nexa repo add <организация> https://github.com/<организация>/packages --root-key <отпечаток>
nexa sync <организация>
nexa search <пакет>
nexa install <разработчик>.<пакет>
```

---

## Автоматизация через GitHub Actions

Файл `.github/workflows/build-package-db.yml` уже создан в репозитории. Он:

1. Срабатывает на каждый `push` в `main`
2. Запускает Python 3.11
3. Генерирует `stable/index.json` и `testing/index.json`
4. Если индекс изменился — коммитит и пушит изменения

```yaml
# Краткий вид workflow:
name: Build Package Database
on:
  push:
    branches: [main]
jobs:
  build-index:
    runs-on: ubuntu-latest
    steps:
      - checkout
      - setup-python
      - run: python3 scripts/generate-index.py --channel stable
      - run: python3 scripts/generate-index.py --channel testing
      - commit-and-push
```

---

## Как пользователь подключается

Один раз на каждом ПК:

```bash
# Добавить общую БД пакетов организации
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <отпечаток-корневого-ключа>

# Синхронизироваться (скачать index.json и проверить подписи)
nexa sync nexa-linux

# Найти пакет
nexa search hello
nexa search web-server

# Установить любой пакет из общей БД
nexa install alice.hello
nexa install bob.web-server
```

После этого все пакеты из общей БД доступны пользователю. При выходе новой версии достаточно сделать `nexa sync` + `nexa upgrade`.

---

## Пример готовой БД

Пример полной структуры лежит в `example-packages/shared-db-example/`:

```
example-packages/shared-db-example/
├── repository.json                      # Дескриптор организации
├── packages/                            # Исходники пакетов от разработчиков
│   ├── alice/hello/package.toml + flake.nix
│   ├── bob/web-server/package.toml + flake.nix
│   └── charlie/editor/package.toml + flake.nix
├── stable/index.json                    # ← Индекс стабильных пакетов (2 пакета)
├── stable/alice/hello/1.0.0/package.toml
├── stable/bob/web-server/2.3.1/package.toml
├── testing/index.json                   # ← Индекс тестовых пакетов (1 пакет)
├── testing/charlie/editor/0.5.0/package.toml
└── metadata/                            # TUF ключи
    ├── root.json
    ├── targets.json
    ├── snapshot.json
    └── timestamp.json
```

Сгенерированный `stable/index.json` содержит записи для `alice.hello` и `bob.web-server` — два разных разработчика, одна общая база.

---

## Безопасность и TUF

Общая БД не доверяется на слово. Цепочка доверия TUF:

```
root.json → timestamp.json → snapshot.json → targets.json → index.json → package.toml
```

- `root.json` — корневой ключ, пользователь привязывает его через `--root-key` один раз
- `targets.json` — подписывает `index.json`, гарантируя что индекс не подменён
- Каждый `package.toml` сверяется по `manifest_sha256` из индекса

Без корневого ключа Nexa отказывается устанавливать пакеты — защита от подмены репозитория.

---

## Скрипт generate-index.py

Полный код: `scripts/generate-index.py`.

Основные возможности:
- Обходит `packages/*/*/package.toml`
- Проверяет duplicates (одинаковый `id` + `version` только один раз)
- Генерирует дайджесты SHA-256 для каждого манифеста
- Сортирует записи по `id` затем `version` (детерминированный вывод)
- Поддерживает каналы `stable`, `testing`, `edge`

Запуск вручную:
```bash
python3 scripts/generate-index.py --repo-root . --channel stable
python3 scripts/generate-index.py --repo-root . --channel testing
```

---

## Пример: Cardinal в базе пакетов

Кардинальный пример уже добавлен в базу пакетов Nexa:

```
packages/cardinal/cardinal/package.toml
```

Его запись apparaît в `testing/index.json` после запуска `scripts/generate-index.py` — пользователи
могут найти его через `nexa search cardinal` и установить через `nexa install cardinal`.

См. `contrib/nexa/README.md` для полного манифеста, тестового репозитория и инструкции по установке.

## Связанная документация

- `docs/package-format/repository.md` — формат репозитория, каналы, индексы
- `docs/package-format/manifest.md` — формат `package.toml`
- `docs/security/key-management.md` — управление ключами TUF
- `docs/organization/central-repository.md` — организация как центральный узел
- `docs/organization/package-submission.md` — как отправить пакет в организацию
- `QUICK_START_PACKAGE.md` — быстрый старт для разработчика
