# Отправка пакета в организацию nexa-linux

Это руководство описывает, как отправить свой пакет в организацию https://github.com/nexa-linux, чтобы другие люди на разных ПК могли устанавливать его через `nexa install`.

---

## Поток отправки

```
1. Форкнете nexa-linux/packages
2. Добавляете свой пакет в packages/<vendor>/<package>/
3. Отправляете Pull Request
4. Maintainers проверяют и сливают PR
5. Пакет доступен всем пользователям
```

---

## Шаг 1 — Форкните репозиторий

Перейдите на https://github.com/nexa-linux/packages и нажмите "Fork".

Если у вас нет доступа к организации напрямую, это единственный способ внести изменения.

---

## Шаг 2 — Добавьте свой пакет

В вашемフォке создайте директорию:

```
packages/<vendor>/<package>/
```

Где `<vendor>` — ваше имя или никнейм (например, `alice`, `bob`, `company-name`), а `<package>` — имя вашего пакета.

### Обязательные файлы

| Файл | Назначение |
|------|------------|
| `package.toml` | Манифест пакета (обязательно) |
| `flake.nix` | Nix-сборка (обязательно) |
| `README.md` | Описание пакета (рекомендуется) |
| `src/` | Исходный код (зависит от пакета) |

### Пример структуры

```
packages/alice/hello/
  package.toml
  flake.nix
  src/main.c
  README.md
```

---

## Шаг 3 — Напишите package.toml

Используйте шаблон ниже. Замените значения на свои.

```toml
schema = 1

[package]
id = "<vendor>.<package>"
name = "<Package Name>"
version = "1.0.0"
description = "Описание вашего пакета"
license = "MIT"
homepage = "https://github.com/<vendor>/<package>"
source_url = "https://github.com/<vendor>/<package>"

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
flake = "github:<vendor>/<package>/<40-hex-revision>"
attribute = "<package>"

[metadata]
maintainer = "<Имя> <email@example.com>"
categories = ["development"]
keywords = ["example", "first-package"]
```

### Важные правила

1. **`package.id` должен содержать точку**: `alice.my-app`, `bob.web-server`. Это предотвращает конфликты имён между разными разработчиками.
2. **`build.flake` должен содержать полную 40-символьную ревизию** — не ветку, не короткий хэш.
3. **Все URL — только `https`**.
4. **`license` должен быть из разрешённого списка SPDX**.

---

## Шаг 4 — Напишите flake.nix

Пример:

```nix
{
  description = "<Package Name> packaged for Nexa";
  inputs.nixpkgs.url = "github:NixOS/nixpkgs/0f5c8f8e4d04b2b0e6d8f5c0a5b0c0d8e4a5b6c7";

  outputs = { self, nixpkgs }@inputs:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
    in {
      packages.${system}.<package> = pkgs.stdenv.mkDerivation {
        name = "<package>-1.0.0";
        src = ./.;
        buildPhase = ''
          # Ваши команды сборки
          gcc -o <package> src/main.c
        '';
        installPhase = ''
          mkdir -p $out/bin
          install -m755 <package> $out/bin/
        '';
      };
    };
}
```

Проверьте локально:

```bash
nix build .#<package>
```

---

## Шаг 5 — Отправьте Pull Request

1. Зафиксируйте изменения:
   ```bash
   git add packages/<vendor>/<package>/
   git commit -m "Add package: <vendor>.<package> v1.0.0"
   git push origin <ваша-ветка>
   ```

2. Перейдите на https://github.com/nexa-linux/packages и создайте Pull Request.

3. В описании PR укажите:
   - Имя пакета
   - Версию
   - Краткое описание
   - Ссылку на исходный код (если не в этом репозитории)

---

## Шаг 6 — После принятия PR

Когда maintainers организации сливают ваш PR:

1. Пакет добавляется в индекс `stable` или `testing`
2. Пользователи на любых ПК могут установить его:

```bash
nexa repo add nexa-linux https://github.com/nexa-linux/packages --root-key <fingerprint>
nexa sync nexa-linux
nexa search <vendor>.<package>
nexa install <vendor>.<package>
```

---

## Чек-лист перед отправкой PR

- [ ] `package.toml` с `schema = 1`
- [ ] `package.id` в формате `<vendor>.<package>`
- [ ] `package.version` — корректный SemVer
- [ ] Все URL — `https`
- [ ] `license` из разрешённого списка SPDX
- [ ] `compatibility.systems` не пуст
- [ ] `build.flake` с полной 40-символьной ревизией
- [ ] Нет `path:/` во flake
- [ ] `nexa build lint package.toml` без ошибок
- [ ] `nix build .#<attribute>` проходит локально
- [ ] `README.md` с описанием добавлен

---

## Вопросы

Создайте issue в https://github.com/nexa-linux/packages