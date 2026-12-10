# Как добавить свой пакет в Nexa — быстрый старт (10 минут)

Это руководство проведёт вас от идеи до команды `nexa install <ваш-пакет>` у любого пользователя.

Если вы хотите опубликовать в центральную организацию **nexa-linux** (так пакет увидят все пользователи), смотрите раздел «Организация nexa-linux».

---

## Шаг 0 — Что понадобится

- Установленный [Nix](https://nixos.org/download) (версия ≥ 2.19)
- Установленный [Rust](https://rustup.ru/) (версия ≥ 1.85)
- Ваша программа, которая собирается через Nix

---

## Шаг 1 — Создайте структуру пакета

Создайте каталог для вашего пакета:

```bash
mkdir -p my-app/src && cd my-app
```

Ваш пакет должен содержать минимум три файла:

```
my-app/
  package.toml    # Манифест — описание пакета
  flake.nix       # Инструкция сборки через Nix
  src/main.c      # Ваш исходный код (пример на C)
```

---

## Шаг 2 — Напишите исходный код (пример)

Создайте `src/main.c`:

```c
#include <stdio.h>

int main(void) {
    printf("Hello from my Nexa package!\n");
    return 0;
}
```

---

## Шаг 3 — Напишите `flake.nix` (сборка через Nix)

Создайте `flake.nix`:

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

**Проверьте, что собирается:**

```bash
nix build .#my-app
```

Если команда прошла без ошибок — ваша сборка готова.

---

## Шаг 4 — Напишите `package.toml` (манифест пакета)

Создайте `package.toml`:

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
channel = "testing"

[[dependencies]]
id = "glibc"
kind = "runtime"

[build]
backend = "nix"
flake = "github:yourname/my-app/a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0"
attribute = "my-app"

[metadata]
maintainer = "Your Name <you@example.com>"
categories = ["development"]
keywords = ["example", "first-package"]
```

### Важные правила заполнения

| Поле | Правило |
|------|---------|
| `id` | 2–64 символа, только `a-z`, `0-9`, `-`, без `--`. Не начинайте и не заканчивайте на `-`. |
| `version` | SemVer 2.0.0 (например, `1.0.0`). Это версия вашей программы, не манифеста. |
| `license` | SPDX из списка: `MIT`, `Apache-2.0`, `GPL-3.0-or-later`, `BSD-3-Clause` и др. |
| `channel` | Для первой публикации используйте `"testing"`. В `stable` пакет попадёт после проверки. |
| `build.flake` | Должна быть **полная 40-символьная ревизия** коммита, не ветка. |
| `build.attribute` | Должно совпадать с именем атрибута во `flake.nix` (в примере выше — `my-app`). |

> ⚠️ Если лицензия `Proprietary` или `LicenseRef-Nexa-Unfree`, пользователь должен будет добавить `--allow-unfree` при установке.

---

## Шаг 5 — Проверьте манифест

Убедитесь, что `nexa` установлен, затем проверьте манифест:

```bash
nexa build lint package.toml
```

Если ошибок нет — манифест корректен.

---

## Шаг 6 — Опубликуйте в репозиторий

### Вариант А — Центральная организация nexa-linux (рекомендуется)

Ваш пакет увидят все пользователи Nexa:

1. Форкните репозиторий https://github.com/nexa-linux/packages
2. Скопируйте свой каталог пакета в `packages/<vendor>/<package>/` (например, `packages/yourname/my-app/`)
3. Отправьте Pull Request в `nexa-linux/packages`
4. Maintainers организации проверят и примут PR
5. Ваш пакет станет доступен через `nexa install`

Пример структуры в организации:

```
packages/yourname/my-app/
  package.toml
  flake.nix
  src/main.c
  README.md
```

### Вариант Б — Свой репозиторий

Пакет будет доступен только тем, кто подключит ваш репозиторий:

1. Создайте HTTPS-хранилище с вашим пакетом
2. Сгенерируйте ключи TUF (root, targets, snapshot, timestamp)
3. Публикуйте через `nexa-publish-core` (библиотека на Rust)
4. Пользователи подключают: `nexa repo add my-repo https://ваш-сервер/ --root-key <fingerprint>`

Подробнее: `docs/development/adding-packages.md` и `docs/organization/package-submission.md`.

---

## Шаг 7 — Пользователь устанавливает ваш пакет

После того как пакет опубликован (в организации или вашем репозитории):

```bash
# Подключить репозиторий (один раз)
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <fingerprint>

# Синхронизироваться
nexa sync nexa-linux

# Найти пакет
nexa search my-app

# Установить
nexa install my-app

# Запустить
my-app
```

---

## Как обновить уже опубликованный пакет

1. Повысьте `package.version` (например, `1.0.0` → `1.0.1`)
2. Исправьте код во флейке, получите новую 40-символьную ревизию
3. Обновите `build.flake` в `package.toml`
4. Снова проверьте: `nexa build lint package.toml` и `nix build .#my-app`
5. Опубликуйте в `testing` и продвиньте в `stable`

> ⚠️ Нельзя опубликовать разные байты под уже выпущенной версией — будет ошибка `PublishError::AlreadyPublished`. Любое исправление — новая версия.

---

## Чек-лист перед публикацией

- [ ] `schema = 1` в начале `package.toml`
- [ ] `package.id` соответствует правилам (2–64 символа, `a-z0-9-`, без `--`)
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https`
- [ ] `license` из разрешённого списка SPDX
- [ ] `compatibility.systems` не пуст
- [ ] `build.flake` содержит полную 40-символьную ревизию
- [ ] Нет `path:/` во `flake.nix`
- [ ] `build.attribute` существует во flake
- [ ] `metadata.maintainer` заполнен
- [ ] `nexa build lint package.toml` без ошибок
- [ ] `nix build .#<attribute>` проходит локально

---

## Готовые примеры

- `example-packages/my-app/` — простой пакет на Nix
- `example-packages/org-package-template/` — шаблон для организации nexa-linux
- `example-packages/my-app-multi/` — мультибэкенд (Nix + apt + pacman)

---

## Если что-то не работает

Создайте issue в репозитории Nexa, укажите:
1. На каком шаге застряли
2. Какую ошибку вы видите
3. Какую операционную систему используете