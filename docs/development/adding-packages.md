# Добавление своего пакета в Nexa — руководство для разработчика

Это руководство написано от первого лица: вы — разработчик, у которого есть программа, и вы хотите, чтобы её можно было поставить командой `nexa install <ваш-пакет>`. Здесь нет абстрактной теории — только конкретные файлы, команды и ошибки, с которыми вы столкнётесь.

Если вы ещё не знаете, что такое Nexa, начните с `README.md`. Для быстрого старта см. `QUICK_START_PACKAGE.md`. Здесь мы идём сразу к делу: от идеи пакета до работающей установки у пользователя.

---

## Содержание

1. [Моя первая публикация: за 15 минут](#моя-первая-publication-za-15-минут)
2. [Что должен знать разработчик перед началом](#что должен знать разработчик)
3. [Шаг 0 — Подготовка вашей программы](#шаг-0-подготовка-вашей-программы)
4. [Шаг 1 — Файл `package.toml` (разбор с примерами)](#шаг-1-файл-package.toml)
5. [Шаг 2 — Nix-флейк для сборки](#шаг-2-nix-флейк-для-сборки)
6. [Шаг 3 — Проверка манифеста без publikции](#шаг-3-проверка-манифеста-без-пublikции)
7. [Шаг 4 — Собственный репозиторий с нуля](#шаг-4-собственный-репозиторий-с-нуля)
8. [Шаг 5 — Опубликовать пакет (код на Rust)](#шаг-5-опубликовать-пакет-код-на-rust)
9. [Шаг 6 — Продвинуть в `stable`](#шаг-6-продвинуть-в-stable)
10. [Шаг 7 — Пользователь ставит ваш пакет](#шаг-7-пользователь-ставит-ваш-пакет)
11. [Примеры реальных пакетов](#примеры-реальных-пакетов)
12. [Обновление уже опубликованного пакета](#обновление-уже-опубликованного-пакета)
13. [Зависимости между вашими пакетами](#зависимости-между-вашими-пакетами)
14. [Чек-лист перед публикацией](#чек-лист-перед-публикацией)
15. [Частые ошибки разработчика](#частые-ошибки-разработчика)

---

## Моя первая публикация: за 15 минут

Если вы хотите увидеть всё целиком, прежде чем читать детали — вот самый короткий путь от `package.toml` до установки:

```bash
# 1. Создаём каталог пакета
mkdir my-app && cd my-app

# 2. Пишем package.toml (пример ниже в разделе "Пример: простой бинарник")
cat > package.toml <<'EOF'
schema = 1
[package]
id = "my-app"
name = "My App"
version = "1.0.0"
description = "My first Nexa package"
license = "MIT"
[compatibility]
systems = ["x86_64-linux"]
[repository]
channel = "stable"
[build]
backend = "nix"
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "hello"
[metadata]
maintainer = "you@example.com"
EOF

# 3. Проверяем манифест
nexa build lint package.toml

# 4. Проверяем, что Nix-сборка работает
nix build .#hello   # или nix build github:NixOS/nixpkgs/...#hello

# 5. Создаём репозиторий и ключи (см. Шаг 4 и Шаг 5)
# 6. Публикуем через nexa-publish-core (см. Шаг 5)
# 7. Пользователь ставит:
#    nexa repo add my-repo https://your-repo/ --root-key <fingerprint>
#    nexa sync my-repo
#    nexa install my-app
```

---

## Что должен знать разработчик перед началом

Nexa — это не обычный репозиторий вроде AUR или crates.io. Вы не заливаете готовый бинарный файл. Вы предоставляете:

1. **Манифест `package.toml`** — описание пакета (данные, не код).
2. **Nix-флейк с pinned ревизией** — инструкцию, как собрать программу из исходников.
3. **Ключи подписи TUF** — чтобы пользователи могли доверять вашему репозиторию.

Важное правило: **Nexa не принимает shell-скрипты, хуки или произвольные команды сборки.** Всё выражается полями манифеста с валидированными типами. Это значит, что вы не можете написать `build: ./install.sh`. Вы должны описать, что собирать (через Nix), и Nexa sama construit.

Вторая важность: **команды `nexa publish` ещё нет** (это работа Phase 9). Публикация идёт через библиотеку `nexa-publish-core` на Rust. Если вы не пишете на Rust, вам понадобится кто-то, кто вызовет этот код от вашего имени, или подождать реализации CLI.

---

## Шаг 0 — Подготовка вашей программы

Перед тем как писать `package.toml`, убедитесь, что ваша программа уже собирается через Nix. Если у вас обычный C/Rust/Go-проект, вам нужен `flake.nix`, который выдаёт атрибут с вашей программой.

Пример минимального `flake.nix` для программы на C:

```nix
{
  description = "My app packaged for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.my-app = pkgs.stdenv.mkDerivation {
        name = "my-app-1.0.0";
        src = pkgs.fetchFromGitHub {
          owner = "yourname";
          repo = "my-app";
          rev = "abc123...";      # полный 40-символьный коммит
          sha256 = "sha256-...";   # hash исходников
        };
        buildInputs = [ ];
        buildPhase = ''
          make
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 my-app $out/bin/
        '';
      };
    };
}
```

Проверьте локально:

```bash
nix build .#my-app
```

Если сборка прошла — вы готовы к написанию `package.toml`.

---

## Шаг 1 — Файл `package.toml` (разбор с примерами)

Файл `package.toml` живёт в корне вашего пакета. Это единственный файл, который пользователь видит в репозитории Nexa. Ниже — разбор каждого поля с живыми примерами.

### Минимальный пример (простой бинарник)

```toml
schema = 1

[package]
id = "my-app"
name = "My App"
version = "1.0.0"
description = "My first Nexa package"
license = "MIT"
homepage = "https://github.com/yourname/my-app"
source_url = "https://github.com/yourname/my-app"

[compatibility]
systems = ["x86_64-linux"]
min_nexa = "0.1.0"

[repository]
channel = "stable"

[[dependencies]]
id = "glibc"
kind = "runtime"

[build]
backend = "nix"
flake = "github:yourname/my-app-flake/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-app"
unfree = false

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
keywords = ["example", "first-package"]
definition_license = "MIT"
```

### Разбор полей

**`schema`** — всегда `1`. Не `1.0`, не `"1"`, а целое число `1`. Если вы потом обновите формат, будет `schema = 2`, и старые клиенты откажутся его читать.

**`[package]`**

| Поле | Обязательно | Что писать | Пример |
|------|-------------|------------|--------|
| `id` | да | 2–64 символа, `a-z`, `0-9`, `-`, без `--`, не начинается и не заканчивается на `-`. Зарезервировано: `nexa`, `system`, `core`, `metadata`, `registry`, `profile`, `generation`, `root`. | `my-app`, `firefox`, `neovim` |
| `name` | да | 1–120 символов. Желательно с большой буквы. | `My App` |
| `version` | да | SemVer 2.0.0. Версия **апстрим-программы**, не манифеста. | `1.0.0`, `2.12.1` |
| `description` | да | 1–500 символов, одна строка. Показывается в `nexa search`. | `My first Nexa package` |
| `license` | да | SPDX из списка ниже. | `MIT` |
| `homepage` | нет | https URL. | `https://github.com/yourname/my-app` |
| `source_url` | нет | https URL исходного репозитория. | `https://github.com/yourname/my-app` |

**Разрешённые лицензии:**
`0BSD`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `BSL-1.0`, `CC0-1.0`, `EPL-2.0`, `ISC`, `LGPL-2.1-only`, `LGPL-2.1-or-later`, `LGPL-3.0-only`, `LGPL-3.0-or-later`, `MIT`, `MPL-2.0`, `OFL-1.1`, `Unlicense`, `Zlib`, `GPL-2.0-only`, `GPL-2.0-or-later`, `GPL-3.0-only`, `GPL-3.0-or-later`, `AGPL-3.0-only`, `AGPL-3.0-or-later`, `EUPL-1.2`, `Proprietary`, `LicenseRef-Nexa-Unfree`.

> ⚠️ `unfree` лицензии (`Proprietary`, `LicenseRef-Nexa-Unfree`) по умолчанию запрещены к установке. Пользователь должен явно указать `allow_unfree = true` в конфиге или использовать `--allow-unfree`. Если ваша программа под proprietary-лицензией, предупредите пользователей.

**`[compatibility]`**

| Поле | Обязательно | Что писать |
|------|-------------|------------|
| `systems` | да | 1–32 Nix-строки системы. Начните с `["x86_64-linux"]`. Если есть ARM сборка — добавьте `"aarch64-linux"`. |
| `min_nexa` | нет | Самая старая версия Nexa, которая умеет устанавливать ваш пакет. Оставьте `"0.1.0"` или уберите. |

**`[repository]`**

| Поле | Обязательно | Что писать |
|------|-------------|------------|
| `channel` | да | `stable`, `testing` или `edge`. Для первой публикации используйте `testing`. Пользователи увидят пакет только в этом канале, пока вы не продвинете его в `stable`. |

**`[[dependencies]]`** — ноль или более таблиц. Если ваша программа не зависит от других Nexa-пакетов, можете не включать этот раздел вообще.

| Поле | Обязательно | Что писать |
|------|-------------|------------|
| `id` | да | ID другого пакета, от которого зависит ваш. | `glibc`, `openssl` |
| `kind` | да | `runtime` (нужна после установки), `build` (только при сборке), `optional` (доп. функционал), `conflict` (не может быть рядом). | `runtime` |
| `version` | нет | Требование SemVer, например `>=2.0, <3`. | `>=1.14` |
| `reason` | нет | До 200 символов. | `Required for TLS` |

**`[build]`**

| Поле | Обязательно | Что писать |
|------|-------------|------------|
| `backend` | нет | Только `nix` в schema 1. По умолчанию `nix`. |
| `flake` | да | Полная ссылка на Nix-флейк с 40-символьной ревизией. См. Шаг 2. |
| `attribute` | да | Имя атрибута во flake, который выдаёт вашу программу. | `my-app` |
| `unfree` | нет | `true`, если для сборки нужен доступ к unfree-пакетам Nixpkgs. |
| `locked_inputs` | нет | Зафиксированные ревизии входов флейка (для воспроизводимости). |

**`[metadata]`**

| Поле | Обязательно | Что писать |
|------|-------------|------------|
| `maintainer` | да | Ваш контакт, до 200 символов. | `Your Name <you@example.com>` |
| `categories` | нет | Из списка: `browser`, `internet`, `development`, `editor`, `graphics`, `multimedia`, `office`, `games`, `system`, `security`, `science`, `fonts`, `desktop`. | `["development"]` |
| `keywords` | нет | До 32, без пробелов. | `["example", "first-package"]` |
| `definition_license` | нет | Лицензия самого манифеста. | `MIT` |

---

## Шаг 2 — Nix-флейк для сборки

Ваш `flake.nix` должен выдать атрибут, который `nexa` сможет собрать. Минимальный пример:

```nix
{
  description = "My app for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.my-app = pkgs.stdenv.mkDerivation {
        name = "my-app-1.0.0";
        src = ./.;  # или fetchFromGitHub с полным rev
        buildInputs = [ ];
        buildPhase = ''
          gcc -o my-app main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 my-app $out/bin/
        '';
      };
    };
}
```

Правила, которые Nexa enforces:

1. **Полная 40-символьная ревизия** в URL флейка. Ветка (`master`, `main`) или короткий хэш (`abc123`) будут отвергнуты с `PublishError::Refused`. Это чтобы завтра флейк не указал на другой код.
2. **Нет `path:/` в продакшене.** `path:/` работает только локально для разработки. При публикации `nexa-publish` откажет.
3. **`attribute` в `package.toml` должен совпадать** с именем атрибута во flake. Если во flake `packages.${system}.my-app`, то в манифесте `attribute = "my-app"`.

Проверка перед публикацией:

```bash
# Собрать локально через flake
nix build .#my-app

# Или проверить, что атрибут существует во внешнем флейке
nix build github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7#hello
```

---

## Мультибэкенд: один пакет для Nix, apt, pacman и своего nexa

В schema 1 `package.toml` поддерживает только один бэкенд — `nix`. Чтобы ваш пакет можно было поставить и через `apt`, и через `pacman`, и через свой `nexa`, используйте **schema 2 с `[[variants]]`**.

Важно: на момент версии 0.1.3 селектор вариантов **ещё не вызывается** при `nexa install`. Селектор описан в коде, но команда установки пока выбирает один бэкенд. Ниже — как подготовить манифест так, чтобы он был готов к мультибэкенду, когда селектор подключат.

### Пример манифеста с вариантами (schema 2)

```toml
schema = 2

[package]
id = "my-app"
name = "My App"
version = "1.0.0"
description = "Cross-platform package for Nexa"
license = "MIT"
homepage = "https://github.com/yourname/my-app"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.2.0"

[repository]
channel = "stable"

# Вариант 1: свой пакетный менеджер Nexa (сборка из исходников через Nix)
[[variants]]
source = "nexa"
backend = "nix"
flake = "github:yourname/my-app-flake/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-app"
systems = ["x86_64-linux", "aarch64-linux"]

# Вариант 2: Debian/Ubuntu (apt)
[[variants]]
source = "native"
backend = "apt"
package = "my-app"
systems = ["x86_64-linux"]

# Вариант 3: Arch Linux (pacman)
[[variants]]
source = "native"
backend = "pacman"
package = "my-app"
systems = ["x86_64-linux"]

# Вариант 4: свой Nexa-репозиторий (готовый бинарный пакет)
[[variants]]
source = "nexa"
id = "my-app"
version = "1.0.0"
channel = "stable"
systems = ["x86_64-linux"]

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
keywords = ["example", "multi-backend"]
definition_license = "MIT"
```

### Разбор полей варианта

| Поле | Значение | Описание |
|------|----------|----------|
| `source` | `nexa` / `native` | `nexa` — пакет внутри экосистемы Nexa; `native` — системный менеджер пакетов |
| `backend` | `nix`, `apt`, `pacman`, … | Какой бэкенд ставит этот вариант |
| `flake` / `attribute` | для `nix` | Ссылка на флейк и имя атрибута |
| `package` | для `apt`/`pacman` | Имя пакета в системном репозитории |
| `systems` | список | На какие системы применим вариант |

### Как Nexa выберет вариант (когда селектор подключат)

Селектор применяет правила в порядке:

1. **Platform** — подходит ли вариант под текущую ОС и архитектуру
2. **Distribution / version** — подходит ли под дистрибутив
3. **Backend availability** — установлен ли нужный бэкенд
4. **Capability** — есть ли нужные возможности
5. **Source presence** — настроен ли источник
6. **User preference** — что выбрал пользователь (`--backend`, `--variant`)
7. **Priority** — приоритет источника
8. **Name tie-break** — детерминированная окончательная выборка

Это значит: на Ubuntu с установленным `apt` и настроенным своим Nexa-репозиторием пользователь сам решит, что ставить — системный `apt`-пакет или свой Nexa-пакет.

### Пока селектор не подключён

Пока `nexa install` не вызывает селектор вариантов, публикуйте пакет под **одним** бэкендом (рекомендуем Nix — он работает уже сейчас). Когда селектор подключат, вы сможете добавить остальные варианты в тот же `package.toml` без изменения версии пакета.

---

## Шаг 3 — Проверка манифеста без publikции

Перед тем как что-то публиковать, проверьте манифест локально. Это сэкономит время на исправлении ошибок в уже опубликованном индексе.

```bash
# Если у вас собран бинарник nexa:
nexa build lint package.toml

# Или через cargo:
cargo run -p nexa-cli -- build lint package.toml
```

**Что проверяется (ошибки блокируют публикацию):**

| Ошибка | Причина | Исправление |
|--------|---------|-------------|
| `missing field: package.id` | Не заполнено обязательное поле | Добавьте `id` |
| `invalid package id` | `id` содержит недопустимые символы | Используйте только `a-z0-9-`, без `--` |
| `non-https URL` | URL начинается с `http://` | Используйте `https://` |
| `unknown license` | Лицензия не из списка | Выберите из списка выше или используйте `Proprietary` |
| `self-dependency` | Зависимость от самого себя | Удалите циклическую зависимость |
| `unpinned flake revision` | В `flake` нет 40-символьного коммита | Исправьте на полную ревизию |

**Что даёт предупреждение (не блокирует, но лучше исправить):**

- Нестандартная капитализация `name` (желательно с большой буквы)
- Версия `0.0.0`
- Отсутствие `categories`
- `unfree = true` на permissive лицензии

Команда завершается с ненулевым кодом, если есть ошибки. Исправьте их перед публикацией.

---

## Шаг 4 — Собственный репозиторий с нуля

Вы можете использовать существующий репозиторий (если у вас есть доступ к чужому) или создать свой. Ниже — как создать свой с нуля.

### Что такое репозиторий Nexa

Репозиторий — это статические файлы по HTTPS. Никакого API, никакой серверной логики. Любой хостинг (GitHub Pages, Netlify, свой сервер) подойдёт. Аутентичность обеспечивают подписи, не транспорт.

### 1. Сгенерируйте ключи TUF

Nexa использует четыре ключа:

| Роль | Подписывает | Где хранится |
|------|-------------|--------------|
| `root` | Корневые метаданные и ротации | Автономный носитель, отдельно от сервера |
| `targets` | Что можно устанавливать (индексы) | Сервер публикации |
| `snapshot` | Консистентность targets | Сервер публикации |
| `timestamp` | Свежесть метаданных | Сервер публикации |

Ключи генерируются через `nexa-signing` (Rust):

```rust
use nexa_signing::keys::KeySet;

let keys = KeySet::generate_in(&Path::new("./keys"))?;
// Создаёт: root.key, targets.key, snapshot.key, timestamp.key
```

Ключи пишутся с правами `0600`. Корневой ключ never никуда не выгружается — он живёт на отдельном носителе (USB, encrypted volume, paper).

### 2. Создайте дерево репозитория

```rust
use nexa_publish_core::repo::{Repository, RepositoryKind};
use nexa_publish_core::Channel;

let repo = Repository::create(
    &Path::new("./my-repo"),
    "my-repo",
    "My Personal Repository",
    RepositoryKind::Community,
    "https://packages.example.com/my-repo/",
    &[Channel::Stable, Channel::Testing],
)?;
```

Это создаст:
```
my-repo/
  repository.json
  stable/
  testing/
  metadata/
```

`repository.json` — это дескриптор, подписанный ключом targets. Пользователи будут добавлять ваш репозиторий по URL `https://packages.example.com/my-repo/`.

### 3. Залейте на HTTPS-сервер

Скопируйте дерево на любой HTTPS-хостинг. Важное правило:

- `metadata/` должен отдаваться с `Cache-Control: no-cache` (файл `timestamp.json` несёт свежесть).
- `packages/` может кэшироваться вечно (защищают подписанные дайджесты).

Nexa не загружает `http://` с не-loopback хоста. HTTPS обязателен.

---

## Шаг 5 — Опубликовать пакет (код на Rust)

Команды `nexa publish` ещё нет. Публикация идёт через библиотеку `nexa-publish-core` на Rust. Вот полный пример:

```rust
use nexa_publish_core::{
    pipeline::{publish, PublishRequest},
    repo::{Repository, Channel},
};
use nexa_signing::keys::KeySet;
use nexa_publish_core::ExpiryPolicy;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // 1. Загружаем ключи
    let keys = KeySet::load_from(&Path::new("./keys"))?;

    // 2. Загружаем существующий репозиторий (или создаём через Repository::create)
    let repo = Repository::load(&Path::new("./my-repo"))?;

    // 3. Читаем манифест
    let text = std::fs::read_to_string("package.toml")?;

    // 4. Публикуем в канал testing
    let outcome = publish(
        &keys,
        &PublishRequest {
            repository: &repo,
            manifest_text: &text,
            channel: Channel::Testing,
            published_by: "your-name".into(),
            outputs: vec![],
            derivation: None,
        },
        &ExpiryPolicy::default(),
    )?;

    println!("Published: changed={}", outcome.changed);
    Ok(())
}
```

### Что происходит внутри `publish`

1. **Парсит и валидирует** манифест (все правила из Шага 1 и Шага 3).
2. **Пишет** `packages/<id>/<version>/package.toml` — буквально эти байты. Их дайджест попадает в индекс.
3. **Добавляет запись** в `<channel>/index.json` — одну строку с вашим пакетом, версией, системами, дайджестом манифеста.
4. **Пишет `publication.json`** — кто pubblicato, когда, какие артефакты.
5. **Переподписывает цепочку** — targets, snapshot, timestamp.
6. **Пишет через `write_chain`** — стажирует `metadata.staging/` и меняет местами переименованиями, так что читатель никогда не видит половинно записанную цепочку.

### Правила публикации (запомните)

| Правило | Что значит | Что делать при нарушении |
|---------|------------|--------------------------|
| `build.flake` с полной ревизией | 40 символов, не ветка | Исправьте flake URL |
| `repository.channel` = канал публикации | Нельзя публиковать `testing` в `stable` | Приведите канал к единому |
| Identical байты = `changed = false` | Повторная публикация того же — ок | Ничего |
| Разные байты под той же версией = `PublishError::AlreadyPublished` | Нельзя подсунуть новый код под старую версию | Выпустите новую версию (bump `package.version`) |

> 💡 **Совет:** Любое исправление ошибки в пакете — это новая версия. Не пытайтесь заменить уже опубликованную версию. Это защита от подмены кода под доверенной версией (D-021).

---

## Шаг 6 — Продвинуть в `stable`

После публикации в `testing` ваш пакет виден только тем, кто явно подключил канал `testing`. Чтобы попасть в `stable` (по умолчанию всем пользователям), нужно продвинуть:

```rust
use nexa_publish_core::pipeline::promote;
use nexa_publish_core::repo::{Repository, Channel};
use nexa_signing::keys::KeySet;

let keys = KeySet::load_from(&Path::new("./keys"))?;
let repo = Repository::load(&Path::new("./my-repo"))?;

promote(
    &keys,
    &repo,
    "my-app",
    "1.0.0",
    Channel::Testing,
    Channel::Stable,
    &ExpiryPolicy::default(),
)?;
```

Что происходит: запись из `testing/index.json` копируется в `stable/index.json` вместе с дайджестами артефактов. **Ничего не пересобирается** — `stable` содержит бит-в-бит то, что было в `testing` (D-020).

После этого пользователи, у которых канал `stable` по умолчанию, увидят ваш пакет при следующей `nexa sync`.

---

## Шаг 7 — Пользователь ставит ваш пакет

Вот что делает пользователь, который хочет поставить ваш пакет:

```bash
# 1. Добавляет ваш репозиторий
nexa repo add my-repo https://packages.example.com/my-repo/ --root-key <fingerprint>

# 2. Синхронизируется
nexa sync my-repo

# 3. Ищет пакет
nexa search my-app

# 4. Смотрит информацию
nexa info my-app

# 5. Ставит
nexa install my-app

# 6. Если пакет под unfree лицензией:
nexa install my-app --allow-unfree
```

### `--root-key` — откуда взять

Это 64 hex-символа, отпечаток вашего корневого ключа. Вы должны сообщить его пользователям извне (на сайте, в README, по email). Первый `sync` сравнит отпечаток и откажет, если не совпадёт.

Если пользователь не знает отпечаток:

```bash
nexa sync my-repo
# error: … the server presented <fingerprint> …
# note: confirm it out of band and pin it with `nexa repo add ... --root-key <fingerprint>`
```

Сервер напечатает свой отпечаток — пользователь сверяет с вашим и решает, доверять или нет.

---

## Примеры реальных пакетов

### Пример 1: Простой бинарник (уже разобран выше)

`my-app`, лицензия `MIT`, одна зависимость `glibc`, флейк с `attribute = "my-app"`.

### Пример 2: Программа с зависимостями

```toml
schema = 1

[package]
id = "my-web-server"
name = "My Web Server"
version = "2.3.1"
description = "A small web server written in Rust"
license = "Apache-2.0"
homepage = "https://github.com/yourname/my-web-server"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]

[repository]
channel = "stable"

[[dependencies]]
id = "openssl"
kind = "runtime"
version = ">=1.1.1, <4"

[[dependencies]]
id = "zlib"
kind = "runtime"

[build]
backend = "nix"
flake = "github:yourname/my-web-server-flake/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-web-server"

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["internet", "server"]
keywords = ["web", "server", "rust"]
```

### Пример 3: Программа под unfree лицензией

```toml
[package]
id = "proprietary-app"
name = "Proprietary App"
version = "5.0.0"
license = "Proprietary"

[build]
unfree = true   # Нужно, если для сборки нужен доступ к unfree-пакетам Nixpkgs
```

Пользователь должен ставить с `--allow-unfree` или иметь `allow_unfree = true` в `config.toml`.

### Пример 4: Программа с build-time зависимостью

```toml
[[dependencies]]
id = "cmake"
kind = "build"   # Нужна только для сборки, не ставится в профиль

[[dependencies]]
id = "openssl"
kind = "runtime" # Нужна и для сборки, и в профиле
```

### Пример 5: Cardinal — контейнерный рантайм (из базы пакетов Nexa)

Cardinal — это демонless Linux OCI контейнерный рантайм, уже включённый в базу пакетов Nexa.
Устанавливается одной командой:

```bash
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
cardinal version
```

Его `package.toml` лежит в `packages/cardinal/cardinal/package.toml`:

```toml
schema = 1

[package]
id = "cardinal"
name = "Cardinal"
version = "2.5.0"
description = "Daemonless Linux OCI container runtime"
license = "Apache-2.0"
homepage = "https://github.com/animesao/cardinal"
source_url = "https://github.com/animesao/cardinal"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.2"

[repository]
channel = "testing"

[build]
backend = "nix"
flake = "github:animesao/cardinal/497f53779d4e734fe371ecb495613cb22e5b2df3"
attribute = "cardinal"

[metadata]
maintainer = "animesao <animesao@users.noreply.github.com>"
categories = ["system", "development"]
keywords = ["container", "oci", "runtime", "linux"]
definition_license = "Apache-2.0"
```

Ключевые моменты:
- **`id = "cardinal"`** — без точек, проходит валидацию `PackageId` (только `a-z0-9-`, без `--`, не зарезервировано).
- **`backend = "nix"`** — в schema 1 только `nix`. Nix необходим на целевой машине.
- **`flake` с полной 40-символьной ревизией** — не ветка, не короткий хэш.
- **Канал `testing`** — пакет в тестовом канале, пока не продвинут в `stable`.

---

## Обновление уже опубликованного пакета

Нашли баг? Хотите выпустить новую версию? **Не sostituйте старую версию.** Выпустите новую:

1. Измените `package.version` (например, с `1.0.0` на `1.0.1`).
2. Исправьте код в флейке (новый коммит, новая 40-символьная ревизия).
3. Обновите `build.flake` в `package.toml` на новую ревизию.
4. Проверьте: `nexa build lint package.toml`.
5. Проверьте сборку: `nix build .#<attribute>`.
6. Публикуйте в `testing` (повторная публикация identical байтов под той же версией даст `changed = false`, разные — ошибку).
7. Продвигайте в `stable`.
8. Пользователи получат обновление при следующем `nexa sync` + `nexa upgrade my-app`.

> 📌 Помните: Publishing **различных** байтов под уже опубликованной версией — `PublishError::AlreadyPublished`. Это не баг, это защита.

---

## Зависимости между вашими пакетами

Если у вас несколько пакетов, и один зависит от другого:

```toml
# package.toml для my-app, который зависит от my-lib
[[dependencies]]
id = "my-lib"
kind = "runtime"
version = ">=2.0, <3"
```

Правила:
- `id` зависимого пакета должен быть зарегистрирован в том же репозитории (или в репозитории, который пользователь подключил).
- Версия зависимого пакета проверяется при резолвинге. Если пользователь имеет `my-lib 1.5`, а ваш `my-app` требует `>=2.0` — установка откажется.
- Циклические зависимости отвергаются.

---

## Чек-лист перед публикацией

Распечатайте и проверяйте каждый раз:

- [ ] `schema = 1` в начале манифеста
- [ ] `package.id` соответствует правилам (2–64 символа, `a-z0-9-`, без `--`, не зарезервировано)
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https` (и `homepage`, и `source_url`, и `build.flake`)
- [ ] `license` из разрешённого списка SPDX
- [ ] `compatibility.systems` не пуст (хотя бы `["x86_64-linux"]`)
- [ ] `repository.channel` совпадает с целевым каналом публикации
- [ ] `build.flake` содержит полную 40-символьную ревизию (не ветку, не короткий хэш)
- [ ] Нет `path:/` в `build.flake` (если не разработка)
- [ ] `build.attribute` существует во flake и собирается
- [ ] `metadata.maintainer` заполнен
- [ ] Манифест проходит `nexa build lint package.toml` без ошибок
- [ ] Сборка проходит локально: `nix build .#<attribute>`
- [ ] Ключи репозитория сгенерированы и защищены правами `0600`
- [ ] Корневой ключ находится на отдельном носителе
- [ ] Репозиторий опубликован по HTTPS
- [ ] `metadata/` обслуживается с `Cache-Control: no-cache`
- [ ] Вы сообщили пользователям `--root-key` отпечаток

---

## Частые ошибки разработчика

| Ошибка | Что вы сделали не так | Как исправить |
|--------|----------------------|---------------|
| `Refused: flake revision not pinned` | В `build.flake` указана ветка (`master`) или короткий хэш | Укажите полную 40-символьную ревизию коммита |
| `PublishError::AlreadyPublished` | Пытаетесь publicar разные байты под той же версией | Повысьте `package.version` и опубликуйте новую версию |
| `Repository channel mismatch` | `repository.channel = "stable"`, а публикуете в `testing` (или наоборот) | Приведите канал манифеста к каналу публикации |
| `NotReproducible` | Нет pinned ревизии и нет `locked_inputs` | Добавьте pinned ревизию или `locked_inputs` |
| `PublishError::Refused` (path:) | `path:/` во flake | Уберите `path:/`, используйте удалённый источник (github:, git+https:, tarball+) |
| `error: root key mismatch` | Отпечаток корневого ключа не совпадает с тем, что apresentou сервер | Получите правильный отпечаток у оператора репозитория |
| `http:// refused` | Ссылка на репозиторий или флейк начинается с `http://` | Используйте `https://` |
| `unknown license` | Лицензия не из списка Nexa | Выберите из списка выше или укажите `Proprietary` |
| `invalid package id` | `id` содержит `--`, начинается на `-`, или зарезервировано | Переименуйте пакет, соблюдая правила |

---

## Где что хранится (быстрая справка)

| Файл / каталог | Назначение |
|----------------|------------|
| `package.toml` | Манифест вашего пакета |
| `flake.nix` | Nix-описание сборки |
| `repository.json` | Дескриптор репозитория (id, каналы, ключи) |
| `<channel>/index.json` | Индекс версий пакетов в канале |
| `packages/<id>/<version>/package.toml` | Опубликованный манифест |
| `metadata/root.json` | Корневой ключ доверия |
| `metadata/targets.json` | Цели установки (чему можно доверять) |
| `metadata/snapshot.json` | Консистентность targets |
| `metadata/timestamp.json` | Свежесть метаданных |

---

## Связанная документация

- `docs/development/master-setup.md` — мастер настройки: подключение репозиториев и публикация своих пакетов
- `docs/organization/central-repository.md` — организация nexa-linux как центральный узел пакетов
- `docs/organization/package-submission.md` — как отправить пакет в nexa-linux
- `docs/package-format/manifest.md` — полное описание формата `package.toml`
- `docs/package-format/repository.md` — структура репозитория, каналы, индексы, цепочка проверки
- `docs/development/publishing.md` — конвейер публикации (`nexa-publish-core`)
- `docs/development/repository-setup.md` — настройка серверной и клиентской стороны репозитория
- `docs/security/key-management.md` — управление ключами TUF (root, targets, snapshot, timestamp)
- `docs/security/threat-model.md` — модели угроз
- `docs/development/release-engineering.md` — процесс релиза, артефакты, подпись манифеста
- `ROADMAP.md`, `DECISIONS.md` — дорожная карта и принятые решения

---

Если у вас остались вопросы — создайте issue в репозиторий Nexa. Укажите, на каком шаге застряли и какую ошибку вы видите.