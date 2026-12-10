# Организация nexa-linux — центральный узел пакетов

Организация **https://github.com/nexa-linux** служит центральным репозиторием пакетов Nexa. Любой разработчик может добавить свой пакет в организацию, а пользователи на любых ПК могут найти и установить его командой `nexa install`.

---

## Содержание

1. [Как это работает](#как-это-работает)
2. [Для разработчиков: добавить свой пакет](#для-разработчиков-добавить-свой-пакет)
3. [Для пользователей: установить пакет из организации](#для-пользователей-установить-пакет-из-организации)
4. [Структура организации](#структура-организации)
5. [Автоматическая публикация (GitHub Actions)](#автоматическая-публикация-github-actions)
6. [Поток принятия пакета](#поток-принятия-пакета)
7. [Чек-лист перед отправкой](#чек-лист-перед-отправкой)

---

## Как это работает

Организация `nexa-linux` хранит два основных репозитория:

| Репозиторий | Назначение |
|-------------|------------|
| `nexa-linux/packages` | Каталог всех пакетов с `package.toml`, индексами и ключами TUF |
| `nexa-linux/packages-build` | GitHub Actions для сборки и публикации пакетов |

Поток:

```
разработчик ─── PR ───▶ nexa-linux/packages ───▶ CI собирает ───▶ пакет доступен
                                                                        │
пользователь ─── nexa repo add ───▶ nexa sync ───▶ nexa install ◀───────┘
```

Пользователь на любом ПК добавляет репозиторий организации один раз, и после этого может ставить любой опубликованный пакет:

```bash
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <fingerprint>
nexa sync nexa-linux
nexa search <пакет>
nexa install <пакет>
```

---

## Для разработчиков: добавить свой пакет

### Шаг 1 — Сделайте форк или создайте ветку

Если у вас нет доступа к организации напрямую, сделате форк репозитория `nexa-linux/packages`, добавьте свой пакет и отправьте Pull Request.

### Шаг 2 — Подготовьте файлы пакета

Создайте директорию с вашим пакетом:

```
packages/<vendor>/<package>/
  package.toml        # Манифест (обязательно)
  flake.nix           # Nix-сборка (обязательно)
  src/                # Исходный код
  README.md           # Описание
```

### Шаг 3 — Напишите `package.toml`

Пример для пакета `my-app` от разработчика `alice`:

```toml
schema = 1

[package]
id = "alice.my-app"
name = "My App"
version = "1.0.0"
description = "A greeting app by alice"
license = "MIT"
homepage = "https://github.com/alice/my-app"
source_url = "https://github.com/alice/my-app"

[compatibility]
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.0"

[repository]
channel = "stable"

[[dependencies]]
id = "glibc"
kind = "runtime"

[build]
backend = "nix"
flake = "github:alice/my-app/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-app"

[metadata]
maintainer = "Alice <alice@example.com>"
categories = ["development"]
keywords = ["example", "greeting"]
```

**Важные правила:**
- `package.id` должен начинаться с вашего имени/никнейма: `alice.my-app`, `bob.web-server` — это предотвращает конфликты имён
- `build.flake` должен содержать полную 40-символьную ревизию коммита
- Все URL — только `https`
- `license` из разрешённого списка SPDX

### Шаг 4 — Напишите `flake.nix`

Пример минимального флейка:

```nix
{
  description = "My App packaged for Nexa";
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

### Шаг 5 — Отправьте Pull Request

1. Сделайте форк `https://github.com/nexa-linux/packages`
2. Добавьте свой пакет в `packages/<vendor>/<package>/`
3. Отправьте PR в `nexa-linux/packages`
4. Maintainers организации проверят и примут PR

---

## Для пользователей: установить пакет из организации

Любой пользователь на любом ПК может подключиться к организации и устанавливать пакеты:

```bash
# 1. Добавить репозиторий организации
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <fingerprint>

# 2. Синхронизироваться
nexa sync nexa-linux

# 3. Найти пакет
nexa search my-app

# 4. Установить
nexa install alice.my-app

# 5. Запустить
alice.my-app
```

### Откуда взять `--root-key`

Отпечаток корневого ключа организации公開 на:
- https://github.com/nexa-linux/packages (в файле `ROOT-KEY` или в descripción репозитория)
- https://packages.nexa.dev/root-key.txt (если настроен отдельный сайт)

Если отпечатка нет под рукой, `nexa sync` покажет отпечаток, который представил сервер — вы можете подтвердить его извне.

---

## Структура организации

```
nexa-linux/                                      # Организация на GitHub
├── packages/                                    # Основной репозиторий пакетов
│   ├── repository.json                          # Дескриптор организации
│   ├── metadata/                                # TUF ключи (root, targets, snapshot, timestamp)
│   │   ├── root.json
│   │   ├── targets.json
│   │   ├── snapshot.json
│   │   └── timestamp.json
│   ├── packages/
│   │   ├── alice/
│   │   │   └── my-app/
│   │   │       ├── package.toml
│   │   │       ├── flake.nix
│   │   │       ├── src/
│   │   │       └── README.md
│   │   └── bob/
│   │       └── web-server/
│   │           ├── package.toml
│   │           └── ...
│   ├── stable/
│   │   └── index.json                           # Индекс стабильных пакетов
│   └── testing/
│       └── index.json                           # Индекс тестовых пакетов
│   └── ROOT-KEY                                 # Отпечаток корневого ключа
├── packages-build/                              # CI для сборки и публикации
│   └── .github/workflows/
│       └── build-and-publish.yml
└── .github/
    └── CODEOWNERS                               #>Maintainers организации
```

---

## Автоматическая публикация (GitHub Actions)

В организации `nexa-linux` можно настроить GitHub Actions, который автоматически собирает и публикует принятые пакеты.

Пример workflow `.github/workflows/build-and-publish.yml` для репозитория `nexa-linux/packages-build`:

```yaml
name: Build and Publish Packages

"on":
  push:
    branches:
      - "main"
  pull_request:
    branches:
      - "main"

permissions:
  contents: read

jobs:
  build-and-validate:
    name: build and validate package
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0

      - name: install Nix
        uses: determinate-systems/nix-installer-action@main

      - name: install Rust toolchain
        uses: dtolnay/rust-toolchain@stable

      - name: validate package.toml
        run: |
          set -euo pipefail
          cargo run -p nexa-cli -- build lint packages/*/*/package.toml

      - name: build with Nix
        run: |
          set -euo pipefail
          for dir in packages/*/*/; do
            echo "Building $dir"
            (cd "$dir" && nix build .#$(basename "$dir"))
          done

      - name: report results
        run: |
          echo "All packages validated and built successfully"
```

---

## Поток принятия пакета

```
1. Разработчик отправляет PR в nexa-linux/packages
2. Maintainers организацииreview PR
3. CI собирает пакет и проверяет манифест
4. При слиянии PR пакет добавляется в индекс stable или testing
5. Пользователи синхронизируются и устанавливают пакет
```

### Каналы

| Канал | Назначение | Кто видит |
|-------|------------|-----------|
| `stable` | Проверенные пакеты | Все пользователи по умолчанию |
| `testing` | Новые пакеты на проверку | Пользователи с `--channel testing` |

Пакет попадает в `stable` только после проверки maintainers организации.

---

## Чек-лист перед отправкой пакета в организацию

- [ ] `package.toml` с `schema = 1`
- [ ] `package.id` начинается с вашего имени: `вашник.пакет`
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https`
- [ ] `license` из разрешённого списка SPDX
- [ ] `compatibility.systems` не пуст
- [ ] `build.flake` содержит полную 40-символьную ревизию
- [ ] Нет `path:/` во flake
- [ ] `build.attribute` существует во flake
- [ ] `metadata.maintainer` заполнен
- [ ] `nexa build lint package.toml` проходит без ошибок
- [ ] `nix build .#<attribute>` проходит локально
- [ ] README.md с описанием пакета добавлен

---

## Связанная документация

- `docs/organization/package-database.md` — общая база данных пакетов через GitHub
- `docs/organization/package-submission.md` — как отправить пакет в организацию
- `docs/development/adding-packages.md` — полное руководство по публикации пакетов
- `QUICK_START_PACKAGE.md` — быстрый старт (10 минут)
- `docs/development/master-setup.md` — мастер настройки для подключения репозиториев
- `docs/package-format/manifest.md` — формат `package.toml`
- `docs/package-format/repository.md` — структура репозитория
- `docs/security/key-management.md` — управление ключами TUF
- `CONTRIBUTING.md` — как внести вклад в проект

---

Если у вас есть вопросы по организации `nexa-linux` — создайте issue в https://github.com/nexa-linux/packages