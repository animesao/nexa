# Как добавить свой пакет в Nexa — руководство для разработчика

Это руководство проведёт вас от идеи до команды `nexa install <ваш-пакет>` у любого пользователя.

Если вы ещё не знаете, что такое Nexa, начните с `README.md`.

---

## Содержание

1. [Принцип работы](#принцип-работы)
2. [Шаг 0 — Что понадобится](#шаг-0-что-понадобится)
3. [Шаг 1 — Создайте структуру пакета](#шаг-1-создайте-структуру-пакета)
4. [Шаг 2 — Напишите `package.toml`](#шаг-2-напишите-package.toml)
5. [Шаг 3 — Напишите `flake.nix`](#шаг-3-напишите-flake.nix)
6. [Шаг 4 — Проверьте манифест](#шаг-4-проверьте-манифест)
7. [Шаг 5 — Отправьте Pull Request](#шаг-5-отправьте-pull-request)
8. [Шаг 6 — Бот обновит индекс](#шаг-6-бот-обновит-индекс)
9. [Шаг 7 — Пользователи ставят ваш пакет](#шаг-7-пользователи-ставят-ваш-пакет)
10. [Пример: полный пакет](#пример-полный-пакет)

---

## Принцип работы

Nexa — это децентрализованный менеджер пакетов. Вместо центрального сервера с API используется статический GitHub-репозиторий с файлами:

```
packages/<разработчик>/<пакет>/
  package.toml   # манифест — описание пакета
  flake.nix      # инструкция сборки через Nix
```

Скрипт `scripts/generate-index.py` обходит все `package.toml` и строит `index.json` — единый индекс всех пакетов. Пользователь подключается к репозиторию одной командой и получает доступ ко всем пакетам сразу:

```
Разработчики ─── PR ───▶ GitHub (пакеты + index.json) ───▶ nexa sync ───▶ nexa install
                                                                     ▲
                                                               Пользователи на любых ПК
```

Бот `nexa-linux` автоматически regenerates индексы каждые 6 часов.

---

## Шаг 0 — Что понадобится

- Установленный [Nix](https://nixos.org/download) (версия ≥ 2.19)
- Ваша программа, которая собирается через Nix
- Аккаунт на GitHub с доступом к репозиторию `animesao/nexa` (или право делать форк)

---

## Шаг 1 — Создайте структуру пакета

Создайте каталог для вашего пакета:

```bash
mkdir -p packages/<ваш-имя>/<ваш-пакет> && cd packages/<ваш-имя>/<ваш-пакет>
```

Ваш пакет должен содержать минимум два файла:

```
packages/<ваш-имя>/<ваш-пакет>/
  package.toml    # Манифест — описание пакета
  flake.nix       # Инструкция сборки через Nix
```

---

## Шаг 2 — Напишите `package.toml`

Пример минимального манифеста:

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
systems = ["x86_64-linux", "aarch64-linux"]
min_nexa = "0.1.2"

[repository]
channel = "testing"

[build]
backend = "nix"
flake = "github:yourname/my-app/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-app"

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
keywords = ["example", "first-package"]
definition_license = "MIT"
```

### Правила для `package.id`:

- 2–64 символа, только `a-z`, `0-9`, `-`
- Не начинается и не заканчивается на `-`
- Не содержит `--` (двойного дефиса)
- Не зарезервировано: `nexa`, `system`, `core`, `metadata`, `registry`, `profile`, `generation`, `root`
- **Без точек** — `cardinal` ✓, `my.app` ✗

### Правила для `build.flake`:

- Должна быть полная 40-символьная ревизия коммита (не ветка, не короткий хэш)
- Формат: `github:owner/repo/<40-hex-revision>`
- Пример: `github:yourname/my-app/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0`

---

## Шаг 3 — Напишите `flake.nix`

Ваш `flake.nix` должен выдать атрибут, который `nexa` сможет собрать:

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
        src = ./.;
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

Проверьте локально:

```bash
nix build .#my-app
```

---

## Шаг 4 — Проверьте манифест

Перед отправкой PR проверьте манифест:

```bash
# Если у вас есть собранный nexa:
nexa build lint package.toml

# Или через Python (структурная проверка):
python3 -c "
import tomllib
m = tomllib.load(open('package.toml', 'rb'))
assert m['schema'] == 1
assert m['package']['id'] == 'my-app'
assert m['build']['backend'] == 'nix'
print('OK')
"
```

---

## Шаг 5 — Отправьте Pull Request

1. Сделайте форк репозитория `animesao/nexa`
2. Добавьте свою папку `packages/<ваш-имя>/<ваш-пакет>/`
3. Закоммитьте и отправьте в свой форк
4. Сделайте Pull Request в `animesao/nexa`
5. Maintainers просмотрят и.merge

---

## Шаг 6 — Бот обновит индекс

После слияния PR в `main`:

1. Срабатывает workflow `build-package-db.yml`
2. Скрипт `scripts/generate-index.py` сканирует все `package.toml`
3. Генерирует `stable/index.json` и `testing/index.json`
4. Коммит `docs: regenerate package database index` попадает в `main`

Также бот `nexa-linux` запускается по расписанию каждые 6 часов и перепроверяет индексы.

---

## Шаг 7 — Пользователи ставят ваш пакет

```bash
# Пользователь подключается к репозиторию
nexa repo add nexa-linux https://github.com/animesao/nexa/ --root-key <fingerprint>

# Синхронизируется
nexa sync nexa-linux

# Ищет пакет
nexa search my-app

# Ставит
nexa install my-app

# Проверяет
my-app --version
nexa verify
```

---

## Пример: полный пакет

Вот готовый пример из базы пакетов Nexa — `cardinal` (контейнерный рантайм):

`packages/cardinal/cardinal/package.toml`:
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

Устанавливается одной командой:
```bash
curl -fsSL https://raw.githubusercontent.com/animesao/nexa/main/scripts/install.sh | sh
cardinal version
```

---

## Чек-лист перед PR

- [ ] `schema = 1` в начале манифеста
- [ ] `package.id` соответствует правилам (2–64 символа, `a-z0-9-`, без `--`, без точек, не зарезервировано)
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https` (`homepage`, `source_url`, `build.flake`)
- [ ] `license` из разрешённого списка SPDX
- [ ] `compatibility.systems` не пуст (хотя бы `["x86_64-linux"]`)
- [ ] `repository.channel` совпадает с целевым каналом публикации
- [ ] `build.flake` содержит полную 40-символьную ревизию
- [ ] `build.attribute` существует во flake и собирается (`nix build .#<attribute>`)
- [ ] `metadata.maintainer` заполнен
- [ ] Манифест проходит `nexa build lint package.toml` без ошибок

---

## Связанная документация

- `docs/package-format/manifest.md` — полное описание формата `package.toml`
- `docs/package-format/repository.md` — структура репозитория, каналы, индексы
- `docs/development/adding-packages.md` — подробное руководство по добавлению пакетов
- `docs/security/key-management.md` — управление ключами TUF
- `QUICK_START_PACKAGE.md` — быстрый старт (10 минут)

---

Если у вас остались вопросы — создайте issue в репозиторий Nexa. Укажите, на каком шаге застряли и какую ошибку вы видите.
