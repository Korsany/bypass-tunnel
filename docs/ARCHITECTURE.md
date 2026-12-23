# Архитектура и контекст проекта

## Цели
- Мгновенный старт, минимальный вес APK (цель ~10–15 МБ на `arm64-v8a` split, `-s -w`, R8).
- Два режима UX: **Simple** (одна кнопка для семьи) и **Pro** (тонкая настройка).
- Автоподбор рабочих стратегий/профилей для Telegram, YouTube, Claude, Gemini.
- Android без root через один `VpnService` (один TUN fd).

## Находки с рабочей машины и конфигов
- **`awg-configs.zip`**: формат **AmneziaWG v1.5 / v2** — кроме стандартных WG-полей и `Jc/Jmin/Jmax/S1/S2/H1..H4` содержит **`S3`, `S4` и `I1 = <b 0xc5...>`** (CPS/signature packet).
  - Вывод: использовать актуальный **`amneziawg-go`** (не старые Rust-форки WG).
  - В архиве WARP-профили (`172.16.0.2`, пресеты DNS: `1111`, `8888`, `bezmezhau`, `geodema`, `geohide`, `malw`).
- **Текущий DPI-сетап на ПК**:
  - `zapret-discord-youtube-linux` (`nfqws`): `fake multisplit` (`seqovl=664/681`, `pos=1`, `fooling=ts`, `repeats=8`), `hostfakesplit` (`www.google.com` для Google/YouTube), fake QUIC + `stun.bin` / `tls_clienthello_max_ru.bin`.
  - `zapret-stable`: `doh_resolver.py` (Cloudflare DoH) + `zapret_watchdog.sh` + `strategies.list`.
  - `tg-ws-proxy`: локальный прокси для Telegram.
  - `verge-mihomo`: подписки + auto `url-test` (`http://www.gstatic.com/generate_204`).

## Стек
- **Core (`core/`)**: Go (`go` + `gomobile` / `c-shared`). Единый рантайм, раз уж `amneziawg-go` уже требует Go.
  - `pkg/config`: парсер AmneziaWG v1/v1.5/v2 `.conf` и `.zip`.
  - `pkg/awg`: обёртка над `amneziawg-go` + `protect(fd)` callback.
  - `pkg/dpi`: CGo-обёртка над `ciadpi` (`cgo/ciadpi/`).
  - `pkg/tgws`: встроенный `tg-ws-proxy` (Telegram DC over WS).
  - `pkg/doh`: DoH-резолвер.
  - `pkg/router`: Policy Router (TG / YT / AI / App / CIDR).
  - `pkg/probe`: Auto-Probe / Watchdog (аналог `zapret_watchdog.sh` + `mihomo url-test`).
- **Android (`android/`)**: Kotlin + Material Components 3 (XML, без Compose для меньшего APK и быстрого старта).
  - Ориентир дизайна: **WG Tunnel** (flat dark charcoal + muted sage/teal-green акценты, крупные rounded свитчеры, outlined text fields, чипы, 4 вкладки в нижнем баре: Главная / Auto-tunnel / Pro / Справка).

## Инструменты на машине
- Есть: `java 21`, `go 1.27.5` (`~/.local/go`), `gomobile` / `gobind`, `gcc`, `clang`, `git`, `ANDROID_HOME=/opt/android-sdk` (`ndk 28.2.13676358`, `cmake`, `platforms`, `build-tools`, `platform-tools`, `cmdline-tools`).

## Этапы
0. Скелет проекта (готово).
1. `go` + `gomobile`, `core.aar`, `VpnService` + `amneziawg-go/v3` (импорт `.conf` / `.zip`) — готово.
2. `tg-ws-proxy` + `DoH` (stdlib Go, `protect(fd)`) — готово.
3. `ciadpi` v17.3 через CGo + пресеты стратегий под `strategies.list` — готово (`core.aar` ~3.2 МБ на `arm64-v8a`).
4. `Auto-Probe` + `Policy Router` (TG / YouTube / Claude / Gemini / Roblox) — готово.
5. Material 3 UI (4 вкладки: Главная / Auto-tunnel / Pro / Справка), связка сервисов — готово. Дальше: финальная сборка APK, проверка размера (`R8`, `arm64-v8a`) и тест на устройстве.
