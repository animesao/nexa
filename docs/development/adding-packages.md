# Добавление пакета в репозиторий Nexa — пошаговое руководство

Это руководство описывает полный путь пакета: от файла `package.toml` до установки через `nexa install`. Оно актуально для версии **0.1.2** и для ветки `arena/dbef1378-nexa`.

Если вы только хотите **установить** уже опубликованный пакет — смотрите раздел «Установка на клиенте» ниже. Если вы хотите **опубликовать свой пакет** в репозитории Nexa — читайте целиком.

---

## Содержание

1. [Версия и релиз](#версия-и-релиз)
2. [Что нужно для пакета](#что нужно для пакета)
3. [Шаг 1 — Написать манифест `package.toml`](#шаг-1—написать-манифест-package.toml)
4. [Шаг 2 — Проверить манифест](#шаг-2—проверить-манифест)
5. [Шаг 3 — Подготовить сборку (Nix)](#шаг-3—подготовить-сборку-nix)
6. [Шаг 4 — Подготовить ключи репозитория](#шаг-4—подготовить-ключи-репозитория)
7. [Шаг 5 — Создать репозиторий](#шаг-5—создать-репозиторий)
8. [Шаг 6 — Опубликовать пакет](#шаг-6—опубликовать-пакет)
9. [Шаг 7 — Продвинуть в канал `stable`](#шаг-7—продвинуть-в-kanal-stable)
10. [Установка на клиенте](#установка-на-клиенте)
11. [Пример: пакет `hello`](#пример-пакет-hello)
12. [Чек-лист перед публикацией](#чек-лист-перед-публикацией)
13. [Частые ошибки](#частые-ошибки)
14. [Где что хранится](#где-что-хранится)

---

## Версия и релиз

Текущая версия Nexa — **0.1.2**. Релиз `v0.1.2` опубликован на:

- **GitHub Releases:** https://github.com/animesao/nexa/releases/tag/v0.1.2
- **GitHub Packages (generic):** https://github.com/animesao/nexa/packages
- **Docker-образ:** `ghcr.io/animesao/nexa:0.1.2`

Версия workspace указана в `Cargo.toml` (`[workspace.package] version = "0.1.2"`). При добавлении нового пакета в репозиторий версия пакета задаётся отдельно — в его `package.toml` (`package.version`), и не зависит от версии самого менеджера Nexa.

---

## Что нужно для пакета

Минимальный набор:

| Компонент | Назначение |
|-----------|------------|
| `package.toml` | Манифест пакета — данные, не код. Описывает имя, версию, зависимости, лицензию и способ сборки. |
| Nix flake с pinned revision | Источник для сборки через бэкенд `nix`. Ревизия должна быть полной 40-символьной. |
| Ключи подписи (root, targets, snapshot, timestamp) | TUF-ключи для подписи индекса репозитория. |
| HTTPS-хранилище (или локальная директория) | Где будет жить дерево репозитория (`repository.json`, `index.json`, `packages/`, `metadata/`). |

Nexa не принимает shell-скрипты, хуки или произвольные команды сборки. Всё выражается полями манифеста с валидированными типами.

---

## Шаг 1 — Написать манифест `package.toml`

Создайте файл `package.toml` в корне пакета. Полный пример:

```toml
schema = 1

[package]
id = "hello"
name = "Hello World"
version = "2.12.1"
description = "A friendly greeting program"
license = "GPL-3.0-or-later"
homepage = "https://www.gnu.org/software/hello/"
source_url = "https://git.savannah.gnu.org/cgit/hello.git"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.0"

[repository]
channel = "stable"

[[dependencies]]
id = "libc"
kind = "runtime"

[build]
backend = "nix"
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"
unfree = false

[metadata]
maintainer = "Nexa Core <core@nexa.dev>"
categories = ["development"]
keywords = ["gnu", "hello", "example"]
definition_license = "MIT"
```

### Разбор полей

**`schema`** — обязателен, должен быть `1`. Если клиент не понимает более новый формат, он откажется, а не распарсит наполовину. Это защита от тихих изменений формата.

**`[package]`**

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `id` | да | Идентификатор пакета. 2–64 символа: `a-z`, `0-9`, `-`. Должен начинаться и заканчиваться буквой или цифрой. Нельзя `--`. Зарезервированные имена (`nexa`, `system`, `core`, `metadata`, `registry`, `profile`, `generation`, `root`) запрещены. |
| `name` | да | 1–120 символов. Желательно с большой буквы (иначе предупреждение). |
| `version` | да | SemVer 2.0.0. Описывает версию **апстрим-программы**, не манифеста. `0.0.0` даёт предупреждение. |
| `description` | да | 1–500 символов, одна строка. Показывается в `nexa search`. |
| `license` | да | SPDX-идентификатор из curated-списка Nexa. |
| `homepage` | нет | https URL. |
| `source_url` | нет | https URL исходного репозитория. |

**Список разрешённых лицензий:**
`0BSD`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CC0-1.0`, `EPL-2.0`, `ISC`, `LGPL-2.1-only`, `LGPL-2.1-or-later`, `LGPL-3.0-only`, `LGPL-3.0-or-later`, `MIT`, `MPL-2.0`, `OFL-1.1`, `Unlicense`, `Zlib`, `GPL-2.0-only`, `GPL-2.0-or-later`, `GPL-3.0-only`, `GPL-3.0-or-later`, `AGPL-3.0-only`, `AGPL-3.0-or-later`, `EUPL-1.2`, `Proprietary`, `LicenseRef-Nexa-Unfree`.

Примечание: `unfree` лицензии (`Proprietary`, `LicenseRef-Nexa-Unfree`) по умолчанию запрещены к установке. Пользователь должен явно указать `allow_unfree = true` в конфиге или использовать `--allow-unfree`.

**`[compatibility]`**

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `systems` | да | 1–32 уникальные Nix-строки системы, например `x86_64-linux`, `aarch64-linux`. |
| `min_nexa` | нет | Самая старая версия Nexa, которая умеет устанавливать этот пакет. |

**`[repository]`**

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `channel` | да | `stable`, `testing` или `edge`. Это intention of publication. Реальный канал решает индекс репозитория, манифест сам себя не продвигает. |

**`[[dependencies]]`** — ноль или более таблиц. Не более одной записи на пару `(id, kind)`.

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `id` | да | Идентификатор другого пакета. Не должен совпадать с `package.id`. |
| `kind` | да | `runtime` (устанавливается вместе), `build` (только для сборки), `optional` (не устанавливается автоматически), `conflict` (не может быть рядом). |
| `version` | нет | Требование SemVer, например `>=1.2, <2`. |
| `reason` | нет | До 200 символов, показывается в `nexa deps tree`. |

**`[build]`**

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `backend` | нет | Только `nix` в schema 1. По умолчанию `nix`. |
| `flake` | да | Пinned flake reference, например `github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7`. |
| `attribute` | да | Путь к атрибуту Nix, например `hello` или `python3Packages.requests`. |
| `unfree` | нет | Нужно, если для сборки требуется исключение unfree-licenses. |
| `locked_inputs` | нет | Имя входа → зафиксированная ревизия, снимется при публикации. |

**Правило воспроизводимости:** пакет считается устанавливаемым только если его flake содержит зафиксированную ревизию **или** в манифесте есть `locked_inputs`. Без этого `nexa resolve` сообщает `NotReproducible`. Это то, что делает `nexa install` детерминированным даже через месяц.

**`path:/...` (локальный путь)** — только для разработки. Валидатор предупреждает, `nexa-publish` отказывает, арезолвер отвергает как невоспроизводимый.

**`[[build.sources]]`** — список исходников, которые использует сборка. Каждая запись: `kind` (`git`, `tarball`, `archive`), `url` (https), `hash` (SRI `sha256-…` или `sha256:…`), для git — полный 40-символьный `rev`.

**`[metadata]`**

| Поле | Обязательно | Правила |
|------|-------------|---------|
| `maintainer` | да | Контакт, до 200 символов. |
| `categories` | нет | Из фиксированного списка: `browser`, `internet`, `development`, `editor`, `graphics`, `multimedia`, `office`, `games`, `system`, `security`, `science`, `fonts`, `desktop`. |
| `keywords` | нет | До 32, без пробелов, без дублей (без учёта регистра). |
| `definition_license` | нет | Лицензия самого манифеста. |

---

## Шаг 2 — Проверить манифест

Перед публикацией манифест должен пройти валидацию. Ошибки блокируют публикацию и установку; предупреждения — нет.

```bash
# Валидация манифеста
cargo run -p nexa-cli -- build lint path/to/package.toml

# Или, если собран бинарник:
nexa build lint path/to/package.toml
```

**Что проверяется (ошибки):**
- Пустые обязательные поля, некорректные `id`, `systems`, `version`
- Не-https URL, самозависимость, дубли рёбер зависимостей
- Неизвестный backend, не сжатые git-источники, неизвестные лицензии

**Что даёт предупреждение (не блокирует):**
- Нестандартная капитализация имени, версия `0.0.0`, отсутствие категорий
- Дублирующиеся ключевые слова, `unfree` на permissive-лицензии
- Локальный путь flake (всё ещё отвергается резолвером и publisher'ом)

Команда выводит оба списка с позициями в файле и завершается с ненулевым кодом, если найдены ошибки.

---

## Шаг 3 — Подготовить сборку (Nix)

Nexa использует Nix как бэкенд сборки. Вам нужен Nix-флейк с зафиксированной ревизией.

```nix
# flake.nix (пример, рядом с package.toml)
{
  description = "Hello World package for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.hello = pkgs.hello;
      checks.${system}.hello = pkgs.hello;
    };
}
```

Требования к flake:

1. **Полная 40-символьная ревизия** — ветка или короткий хэш отвергаются (`PublishError::Refused`), потому что завтра они могут указывать на другой код.
2. `path:/` — только для разработки,出版 refusé.
3. `attribute` в манифесте должен указывать на существующий атрибут во flake (например, `hello`).

Проверка сборки локально:

```bash
nix build .#hello
# или
nix build github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7#hello
```

---

## Шаг 4 — Подготовить ключи репозитория

Nexa использует TUF с четырьмя ролями ключей:

| Роль | Подписывает | Где хранится |
|------|-------------|--------------|
| `root` | root-метаданные и ротации | автономный носитель, отдельно от хоста публикации |
| `targets` | что можно устанавливать | хост публикации |
| `snapshot` | консистентность targets | хост публикации |
| `timestamp` | свежесть | хост публикации, чаще всего |

```bash
# Генерация набора ключей (в Rust, через nexa-signing)
KeySet::generate_in(&key_dir)?  # создаёт root.key, targets.key, snapshot.key, timestamp.key
```

Ключи пишутся с правами `0600`. Загрузка файла с групповыми/мировыми правами на чтение — ошибка. Один ключ не может использоваться для двух ролей.

**Важно:** корневой ключ никогда не попадает в опубликованное дерево. Он живёт на отдельном носителе и используется только для ротации.

Подробнее: `docs/security/key-management.md`.

---

## Шаг 5 — Создать репозиторий

Репозиторий — это статическое HTTPS-дерево. Никакого API, никакой серверной логики. Любой CDN, статический хост или директория через `rsync` подойдёт. Аутентичность — от подписей, не от транспорта.

Структура:

```
<base-url>/
  repository.json                 дескриптор репозитория
  <channel>/                      stable / testing / edge
    index.json                    один индекс на канал, подписан
  <channel>/<id>/<version>/
    package.toml                  манифест (sha256 указан в индексе)
  <channel>/<id>/<version>/
    *.nar                         опциональный артефакт
  metadata/
    root.json  timestamp.json  snapshot.json  targets.json   TUF цепочка
```

Создание дерева (через библиотеку `nexa-publish-core`, пока нет готовой команды `nexa publish`):

```rust
use nexa_publish_core::repo::{Repository, RepositoryKind};
use nexa_publish_core::Channel;

let repo = Repository::create(
    &dir,
    "my-repo",
    "My Repository",
    RepositoryKind::Community,
    "https://packages.example.org/my-repo/",
    &[Channel::Stable, Channel::Testing],
)?;
```

`create` отказывает, если в директории уже есть `repository.json`, и если список каналов пуст. Дескриптор пишется как подписанный target, так что `base_url` нельзя подменить.

Копируйте дерево на HTTPS-сервер. Настройте `Cache-Control: no-cache` на `metadata/` — файл `timestamp.json` несёт свежесть, и посредник не должен его кэшировать.

Содержимое `packages/` immutable и может кэшироваться вечно — защищают подписанные дайджесты.

Nexa не загружает `http://` с не- loopback хоста, независимо от конфигурации. Нет переключателя «insecure».

---

## Шаг 6 — Опубликовать пакет

Публикация идёт через библиотеку `nexa-publish-core` (команда `nexa publish` ещё не реализована — это работа Phase 9; команда, которая печатает выдуманный вывод, была бы багом).

Пример кода:

```rust
use nexa_publish_core::{
    pipeline::{publish, PublishRequest},
    repo::{Repository, Channel},
};
use nexa_signing::keys::KeySet;
use nexa_publish_core::ExpiryPolicy;

let keys = KeySet::load_from(&key_dir)?;
let repo = Repository::load(&dir)?;
let text = std::fs::read_to_string("package.toml")?;

let outcome = publish(
    &keys,
    &PublishRequest {
        repository: &repo,
        manifest_text: &text,
        channel: Channel::Testing,
        published_by: "release-bot".into(),
        outputs: vec![],
        derivation: Some(drv_path),
    },
    &ExpiryPolicy::default(),
)?;
assert!(outcome.changed);
```

Что происходит по порядку (`pipeline::publish`):

1. Парсит и валидирует манифест.
2. Пишет `packages/<id>/<version>/package.toml` буквально — его дайджест nombers в индекс.
3. Добавляет/обновляет запись в `<channel>/index.json`.
4. Пишет `publication.json` (выводы, derivation, 유지тель, временная метка).
5. Переподписывает цепочку — targets, snapshot, timestamp.
6. Вызывающая сторона пишет её через `nexa_signing::repo::write_chain`, которая стажирует `metadata.staging/` и меняет местами переименованиями, так что читатель никогда не видит половинно записанную цепочку.

**Правила публикации:**

- `build.flake` должен содержать полную 40-символьную ревизию.
- `repository.channel` должен совпадать с каналом, в который вы публикуете. Публикация `testing`-манифеста в `stable` отказывается.
- Повторная публикация identical байтов возвращает `changed = false`.
- Публикация **различных** байтов под уже опубликованной версией — `PublishError::AlreadyPublished`. Это именно то, что мешает скомпрометированному ключу targets подсунуть новый код под версией, которой уже доверяют пользователи (D-021). Любое исправление — новая версия.

---

## Шаг 7 — Продвинуть в канал `stable`

Продвижение копирует запись индекса и дайджесты артефактов из записи публикации. Оно **не пересобирает**, так что `stable` содержит бит-в-бит то, что было в `testing` (D-020).

```rust
promote(
    &keys,
    &repo,
    "hello",
    "2.12.1",
    Channel::Testing,
    Channel::Stable,
    &policy,
)?;
```

После этого клиенты увидят пакет в канале `stable` при следующей синхронизации. Версия `timestamp` продвигается, поэтому клиент, который уже синхронизировался, примет новые документы. Клиент, который не синхронизировался, увидит старые до своей синхронизации — и откажет им, когда они истекут (D-026).

---

## Установка на клиенте

### 1. Добавить репозиторий

```console
$ nexa repo add my-repo https://packages.example.org/my-repo/ --root-key <fingerprint>
```

`--root-key` — отпечаток корневого ключа, 64 hex-символа (SHA-256 над отсортированными id ключей роли root и их материалом). Первый синхрон сравнивает его и отказывает при несовпадении, даже с `--trust-on-first-use`.

Если отпечатка нет под рукой:

```console
$ nexa sync my-repo
error: … the server presented <fingerprint> …
note: confirm it out of band and pin it with `nexa repo add my-repo <url> --root-key <fingerprint>`,
      or accept the risk explicitly with `--trust-on-first-use`
```

Отказ *печатает отпечаток, который представил сервер*, и говорит, как закрепить его. Это не рекомендация — это способ принять решение любым путем (D-019).

Локальное зеркало:

```console
$ nexa repo add local-mirror file:///srv/nexa --kind local --root-key <fingerprint>
$ nexa sync local-mirror
```

### 2. Синхронизировать

```console
$ nexa sync my-repo
```

Синхронизация проверяет цепочку доверия: `root → timestamp → snapshot → targets`, каждый шаг проверяется против ключей и порогов предыдущего, с явным сроком действия. Затем цель — дайджест канального индекса, который загружается и проверяется против него.

### 3. Найти пакет

```console
$ nexa search hello
$ nexa search hello --json
```

### 4. Информация о пакете

```console
$ nexa info hello
```

### 5. Установить

```console
$ nexa install hello
```

Если пакет требует `--allow-untrusted` (например, из AUR или неподписанного репозитория):

```console
$ nexa install hello --allow-untrusted
```

Nexa не расшиляет права неявно: нет автоматического `sudo`, нет изменений загрузчика или разделов, нет правки вашей NixOS-конфигурации. Операции пользовательского профиля пишут под каталог состояния и никогда не повышают привилегии.

---

## Пример: пакет `hello`

Полный пример минимального пакета:

**`package.toml`:**

```toml
schema = 1

[package]
id = "hello"
name = "Hello World"
version = "2.12.1"
description = "A friendly greeting program"
license = "GPL-3.0-or-later"
homepage = "https://www.gnu.org/software/hello/"
source_url = "https://git.savannah.gnu.org/cgit/hello.git"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.0"

[repository]
channel = "stable"

[[dependencies]]
id = "libc"
kind = "runtime"

[build]
backend = "nix"
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"
unfree = false

[metadata]
maintainer = "Nexa Core <core@nexa.dev>"
categories = ["development"]
keywords = ["gnu", "hello", "example"]
definition_license = "MIT"
```

**Проверка:**

```bash
nexa build lint package.toml
```

**Сборка:**

```bash
nix build .#hello
```

**Публикация в `testing`:**

```rust
// через nexa-publish-core, см. Шаг 6
publish(&keys, &PublishRequest {
    repository: &repo,
    manifest_text: &text,
    channel: Channel::Testing,
    published_by: "me".into(),
    outputs: vec![],
    derivation: Some(drv_path),
}, &ExpiryPolicy::default())?;
```

**Продвижение в `stable`:**

```rust
promote(&keys, &repo, "hello", "2.12.1", Channel::Testing, Channel::Stable, &policy)?;
```

**На клиенте:**

```console
nexa repo add my-repo https://packages.example.org/my-repo/ --root-key <fingerprint>
nexa sync my-repo
nexa install hello
nexa run hello   # или просто hello, если на PATH
```

---

## Чек-лист перед публикацией

- [ ] `schema = 1` в начале манифеста
- [ ] `package.id` соответствует правилам (2–64 символа, `a-z0-9-`, без `--`, не зарезервировано)
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https`
- [ ] `license` из разрешенного списка SPDX
- [ ] `compatibility.systems` не пуст
- [ ] `repository.channel` совпадает с целевым каналом публикации
- [ ] `build.flake` содержит полную 40-символьную ревизию (не ветку, не короткий хэш)
- [ ] Нет `path:/` в `build.flake` (если не разработка)
- [ ] `build.attribute` существует во flake
- [ ] `metadata.maintainer` заполнен
- [ ] Манифест проходит `nexa build lint package.toml` без ошибок
- [ ] Сборка проходит локально: `nix build .#<attribute>`
- [ ] Ключи репозитория сгенерированы и защищены правами `0600`
- [ ] Корневой ключ находится на отдельном носителе
- [ ] Репозиторий опубликован по HTTPS
- [ ] `metadata/` обслуживается с `Cache-Control: no-cache`

---

## Частые ошибки

| Ошибка | Причина | Исправление |
|--------|---------|-------------|
| `Refused: flake revision not pinned` | В `build.flake` используется ветка или короткий хэш | Укажите полную 40-символьную ревизию |
| `PublishError::AlreadyPublished` | Разные байты под уже опубликованной версией | Выпустите новую версию (bump `package.version`) |
| `Repository channel mismatch` | `repository.channel` не совпадает с каналом публикации | Приведите к единому каналу |
| `NotReproducible` | Нет pinned ревизии и нет `locked_inputs` | Добавьте pinned ревизию или `locked_inputs` |
| `PublishError::Refused` (path:) | `path:/` во flake | Уберите `path:/`, используйте удалённый источник |
| `error: root key mismatch` | Отпечаток корневого ключа не совпадает | Получите правильный отпечаток у оператора репозитория |
| `http:// refused` | Попытка загрузки HTTP с не-loopback хоста | Используйте HTTPS |

---

## Где что хранится

| Файл / каталог | Назначение |
|----------------|------------|
| `package.toml` | Манифест пакета |
| `flake.nix` | Nix-описание сборки |
| `repository.json` | Дескриптор репозитория (id, каналы, ключи) |
| `<channel>/index.json` | Индекс версий пакетов в канале |
| `packages/<id>/<version>/package.toml` | Опубликованный манифест |
| `metadata/root.json` | Корневой ключ доверия |
| `metadata/targets.json` | Цели установки (чему можно доверять) |
| `metadata/snapshot.json` | Консистентность targets |
| `metadata/timestamp.json` | Свежесть метаданных |
| `Cargo.toml` | Версия самого менеджера Nexa (workspace) |
| `CHANGELOG.md` | История изменений по версиям |

---

## Связанная документация

- `docs/package-format/manifest.md` — полное описание формата `package.toml`
- `docs/package-format/repository.md` — структура репозитория, каналы, индексы, цепочка проверки
- `docs/development/publishing.md` — конвейер публикации (`nexa-publish-core`)
- `docs/development/repository-setup.md` — настройка серверной и клиентской стороны репозитория
- `docs/security/key-management.md` — управление ключами TUF (root, targets, snapshot, timestamp)
- `docs/security/threat-model.md` — модели угроз
- `docs/development/release-engineering.md` — процесс релиза, артефакты, подпись манифеста
- `ROADMAP.md`, `DECISIONS.md` — дорожная карта и принятые решения
