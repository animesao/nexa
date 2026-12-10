# Мастер настройки Nexa — подключение репозиториев и публикация своих пакетов

Это руководство описывает **мастер настройки** (первичную конфигурацию) для пользователя и разработчика:

1. Первичная настройка Nexa на машине (`nexa setup`)
2. Подключение к официальному репозиторию Nexa
3. Создание и настройка своего собственного репозитория для публикации своих пакетов
4. Настройка ключей доверия (TUF)
5. Проверка, что всё работает

Если вы только хотите **установить** пакет из нашего репозитория — читайте разделы 1–3.
Если вы хотите **опубликовать свой пакет** — читайте всё целиком.

---

## Содержание

1. [Первичная настройка (`nexa setup`)](#первичная-настройка-nexa-setup)
2. [Подключение к официальному репозиторию Nexa](#подключение-к-официальному-репозиторию-nexa)
3. [Создание своего репозитория для публикации](#создание-своего-репозитория-для-публикации)
4. [Настройка ключей доверия (TUF)](#настройка-ключей-доверия-tuf)
5. [Публикация своего первого пакета](#публикация-своего-первого-пакета)
6. [Проверка, что всё работает](#проверка-что-всё-работает)
7. [Чек-лист мастера настройки](#чек-лист-мастера-настройки)

---

## Первичная настройка (`nexa setup`)

При первом запуске Nexa на новой машине выполните:

```bash
nexa setup
```

Это интерактивный мастер, который задаёт несколько вопросов и настраивает всё необходимое.

### Что делает мастер

Мастер спрашивает:

| Вопрос | Что выбирать | Зачем |
|--------|--------------|-------|
| Какую дистрибуцию вы используете? | Debian / Ubuntu / Arch / Fedora / … | Определить системный менеджер пакетов |
| Подключить официальный репозиторий Nexa? | `yes` | Чтобы устанавливать пакеты из нашего репозитория |
| Создать свой репозиторий для публикации? | `yes` / `no` | Если хотите публиковать свои пакеты |
| Указать отпечаток корневого ключа? | Да, если есть | Подпись и доверие к репозиторию |
| Где хранить ключи? | Путь к директории | Безопасное хранение приватных ключей |

### Результат работы мастера

После успешного прохождения мастера у вас будет:

- Файл конфигурации `~/.config/nexa/config.toml`
- Подключённый официальный репозиторий Nexa
- (Опционально) Свой репозиторий для публикации
- Настроенные ключи TUF

Пример `config.toml`:

```toml
channel = "stable"
profile = "default"
keep_generations = 10

[paths]
state_dir = "/home/you/.local/state/nexa"
registry  = "/home/you/.local/state/nexa/registry"

[backend]
nix_binary = "nix"
command_timeout_secs = 1800

[policy]
allow_unfree = false
allow_community = false
allow_channels = ["stable"]
```

---

## Подключение к официальному репозиторию Nexa

Если вы пропустили шаг подключения во время мастера, или хотите добавить репозиторий позже:

```bash
# Добавить официальный репозиторий Nexa
nexa repo add nexa-official https://packages.nexa.dev/ --root-key <fingerprint>

# Синхронизироваться
nexa sync nexa-official

# Проверить, что пакеты видны
nexa search hello
```

### Откуда взять `--root-key`

Отпечаток корневого ключа (64 hex-символа) publishes на нашем сайте и в репозитории:

- На сайте: https://packages.nexa.dev/root-key.txt
- В репозитории: https://packages.nexa.dev/metadata/root.json

Пример:

```bash
nexa repo add nexa-official https://packages.nexa.dev/ \
  --root-key a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0c1d2e3f4a5b6c7d8e9f0a1b2

nexa sync nexa-official
```

Если отпечатка нет под рукой, мастер настройки покажет отпечаток, который представил сервер, и предложит подтвердить его извне.

---

## Создание своего репозитория для публикации

Если вы разработчик и хотите публиковать свои пакеты, чтобы другие могли ставить их через `nexa install`, создайте свой репозиторий.

### Шаг 1 — Сгенерируйте ключи TUF

Ключи генерируются один раз и хранятся в безопасности:

```bash
# В Rust (через nexa-signing) или через мастер настройки
nexa setup --generate-keys
```

Ключи:
| Роль | Файл | Где хранится |
|------|------|--------------|
| `root` | `root.key` | Автономный носитель (USB, зашифрованный том) |
| `targets` | `targets.key` | Сервер публикации |
| `snapshot` | `snapshot.key` | Сервер публикации |
| `timestamp` | `timestamp.key` | Сервер публикации |

Права доступа: `0600` (только владелец читает и пишет).

### Шаг 2 — Создайте дерево репозитория

```bash
nexa repo init my-repo \
  --name "My Personal Repository" \
  --url https://packages.example.com/my-repo/ \
  --channels stable,testing \
  --kind community
```

Это создаст директорию `my-repo/` со структурой:

```
my-repo/
  repository.json        # Дескриптор репозитория (подписан)
  stable/                # Канал стабильных пакетов
    index.json           # Индекс версий (подписан)
  testing/               # Канал тестовых пакетов
    index.json
  packages/              # Файлы пакетов
    <id>/<version>/
      package.toml
  metadata/
    root.json            # Корневой ключ доверия
    targets.json         # Цели установки
    snapshot.json        # Консистентность targets
    timestamp.json       # Свежесть метаданных
```

### Шаг 3 — Разместите репозиторий по HTTPS

Скопируйте дерево на любой HTTPS-хостинг (GitHub Pages, свой сервер, статический хостинг):

```bash
# Пример с GitHub Pages
git init my-repo
git add .
git commit -m "Initial repository"
git remote add origin https://github.com/yourname/nexa-repo.git
git push -u origin main

# Включить GitHub Pages в настройках репозитория
```

**Важно:** `metadata/` должен отдаваться с `Cache-Control: no-cache`, а `packages/` — может кэшироваться вечно.

### Шаг 4 — Добавьте свой репозиторий в конфиг

```bash
nexa repo add my-repo https://packages.example.com/my-repo/ --root-key <fingerprint>
nexa sync my-repo
```

---

## Настройка ключей доверия (TUF)

Nexa использует TUF (The Update Framework) для проверки подлинности пакетов. Без ключей доверия пакеты не устанавливаются.

### Как работает цепочка доверия

```
root.json  →  timestamp.json  →  snapshot.json  →  targets.json  →  package.toml
   ↑           ↑               ↑               ↑               ↑
   |           |               |               |               |
Оффлайн ключ   Свежесть      Консистентность  Цели           Дайджест манифеста
(хранится отдельно)   (24 часа)     (цепочка)     (что можно ставить)  (SHA-256)
```

### Управление ключами

| Команда | Назначение |
|---------|------------|
| `nexa setup --generate-keys` | Сгенерировать 4 ключа TUF |
| `nexa repo list --json` | Показать подключённые репозитории и их ключи |
| `nexa sync <repo>` | Синхронизировать и проверить подписи |
| `nexa doctor` | Проверить здоровье установки и ключей |

### Правила безопасности

1. **Корневой ключ never не попадает в опубликованное дерево** — он хранится отдельно
2. **Один ключ не может быть использован для двух ролей** — Nexa это запрещает
3. **Ключи с правами `0600`** —групповые/мировые права на чтение — ошибка
4. **Корневой ключ ротируется отдельно** — через `nexa setup --rotate-keys`

---

## Публикация своего первого пакета

Полный путь от идеи до установки у пользователя.

### Пример: простой пакет `my-app`

**Структура файлов:**

```
my-app/
  package.toml        # Манифест
  flake.nix           # Nix-сборка
  src/main.c          # Исходный код
  README.md           # Описание
```

### package.toml

```toml
schema = 1

[package]
id = "my-app"
name = "My App"
version = "1.0.0"
description = "My first Nexa package"
license = "MIT"
homepage = "https://github.com/yourname/my-app"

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
flake = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7"
attribute = "my-app"

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
keywords = ["example", "first-package"]
```

### flake.nix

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
        src = ./.;
        buildPhase = ''
          gcc -o my-app src/main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 my-app $out/bin/
        '';
      };
    };
}
```

### Публикация (через nexa-publish-core)

```rust
use nexa_publish_core::pipeline::{publish, publish_request};
use nexa_publish_core::repo::{Repository, Channel};
use nexa_signing::keys::KeySet;

let keys = KeySet::load_from(&Path::new("./keys"))?;
let repo = Repository::load(&Path::new("./my-repo"))?;
let text = std::fs::read_to_string("package.toml")?;

let outcome = publish(
    &keys,
    &publish_request::PublishRequest {
        repository: &repo,
        manifest_text: &text,
        channel: Channel::Testing,
        published_by: "you".into(),
        outputs: vec![],
        derivation: None,
    },
    &ExpiryPolicy::default(),
)?;

// Продвижение в stable
promote(&keys, &repo, "my-app", "1.0.0", Channel::Testing, Channel::Stable, &policy)?;
```

### Установка у пользователя

```bash
nexa repo add my-repo https://packages.example.com/my-repo/ --root-key <fingerprint>
nexa sync my-repo
nexa install my-app
```

---

## Мультибэкенд: один пакет для Nix, apt, pacman и своего nexa

Если вы хотите, чтобы ваш пакет ставился не только через Nix, но и через системные менеджеры, используйте `schema 2` с `[[variants]]`:

```toml
schema = 2

[package]
id = "my-app"
name = "My App"
version = "1.0.0"

[[variants]]
source = "nexa"
backend = "nix"
flake = "github:yourname/flake/40-hex-rev"
attribute = "my-app"
systems = ["x86_64-linux", "aarch64-linux"]

[[variants]]
source = "native"
backend = "apt"
package = "my-app"
systems = ["x86_64-linux"]

[[variants]]
source = "native"
backend = "pacman"
package = "my-app"
systems = ["x86_64-linux"]

[[variants]]
source = "nexa"
id = "my-app"
version = "1.0.0"
channel = "stable"
systems = ["x86_64-linux"]
```

> ⚠️ На версии 0.1.3 селектор вариантов ещё не вызывается при `nexa install`. Публикуйте с одним бэкендом (Nix), пока селектор не подключат.

---

## Проверка, что всё работает

После настройки выполните:

```bash
# 1. Проверка здоровья установки
nexa doctor

# 2. Список подключённых репозиториев
nexa repo list --json

# 3. Поиск пакета
nexa search my-app

# 4. Информация о пакете
nexa info my-app

# 5. Установка
nexa install my-app

# 6. Запуск
my-app

# 7. Проверка установки
nexa list
nexa verify
```

При успешной настройке `nexa doctor` покажет все проверки как `Ok`, а `nexa install my-app` установит пакет без ошибок.

---

## Чек-лист мастера настройки

Распечатайте и проверяйте каждый раз при настройке новой машины или нового репозитория:

- [ ] `nexa setup` выполнен, конфигурация создана
- [ ] Официальный репозиторий Nexa подключён (`nexa repo list`)
- [ ] Отпечаток корневого ключа подтверждён извне
- [ ] (Для разработчиков) Свой репозиторий создан и размещён по HTTPS
- [ ] (Для разработчиков) 4 ключа TUF сгенерированы и защищены правами `0600`
- [ ] (Для разработчиков) Корневой ключ хранится на отдельном носителе
- [ ] `nexa sync` проходит без ошибок для всех репозиториев
- [ ] `nexa doctor` показывает все проверки как `Ok`
- [ ] Тестовая установка пакета прошла успешно

---

## Связанная документация

- `docs/development/adding-packages.md` — полное руководство по публикации пакетов
- `docs/package-format/manifest.md` — формат `package.toml`
- `docs/package-format/repository.md` — структура репозитория
- `docs/development/publishing.md` — конвейер публикации (`nexa-publish-core`)
- `docs/development/repository-setup.md` — настройка репозитория
- `docs/security/key-management.md` — управление ключами TUF
- `docs/security/threat-model.md` — модели угроз
- `CONTRIBUTING.md` — как внести вклад в проект

---

Если у вас остались вопросы — создайте issue в репозиторий Nexa. Укажите, на каком шаге мастера настройки застряли и какую ошибку вы видите.