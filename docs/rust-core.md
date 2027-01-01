# Ядро на Rust: состояние

## Пробуждения в простое (по коду, не замерено)
- В Go-ядре нет time.Ticker и постоянных опросов.
- Kotlin: watchdog AWG стоит при выключенном экране, keepalive отключается.
- android-rust: health-поток просыпается каждые 25 с и при выключенном экране
  (потом сразу continue). Кандидат на исправление: ждать события экрана.
- android-rust: UI-тикер 2 с останавливается в onPause.
- Внутренние таймеры amneziawg-go и рантайма Go не проверялись.

## Этап 0: замеры
`scripts/measure.sh size|mem|idle`. Телефон по adb не подключён — сняты только размеры APK (v1.5.1):
- `BypassTunnel-v1.5.1-arm64.apk` (Kotlin + Go): `6 215 206` Б (`classes.dex`: `1 692 276`, `libgojni.so`: `11 075 000`).
- `BypassTunnel-v1.5.1-rust-arm64.apk` (Rust UI + Go): `4 708 655` Б (`classes.dex`: `113 968`, `libgojni.so`: `11 075 000`, `libbypass_rust.so`: `897 720`).
- Окружение: `rustc 1.95.0` (default) + `1.97.0` (установлен), `cargo 1.95.0`, `go 1.27.5`, NDK `28.2.13676358`, `adb` есть (устройств нет).
- Скорость, задержку, память (meminfo) и разряд в простое (idle) на телефоне нужно снять при подключении устройства.

## Этап 1
- AWG: awgtun, коммит 6992ff75. Проверен против amneziawg-go v3.1.20261221
  по loopback (`cargo +1.97.0 run --release`, т.к. awgtun@0.12.0 требует rustc 1.97):
  - `OK   plain WireGuard`
  - `OK   AWG 1.0 (jc, s1-s2, h1-h4)`
  - `OK   AWG 1.5 (+I1)`
  - `OK   AWG 2.0 (s3-s4, ranges)`
  Примечание: для сборки под Android через `1.97.0` нужно поставить таргет `aarch64-linux-android` на тулчейн `1.97.0`.
  Не проверены: rekey, cookie, 3.x, потери, реальный сервер, Android.
  Повторить:
      cd core && go build -o /tmp/awgpeer ./cmd/awgpeer
      cd ../core-rs/interop && AWG_PEER=/tmp/awgpeer cargo +1.97.0 run --release
- Замена gVisor (`smoltcp 0.12.0`, `core-rs/smoltcp-proto`): **тянет с запасом**.
  - `RSS_START`: `2 196 KiB` (для сравнения Go+gVisor пустой процесс: `7 948 KiB`).
  - Конкурентность (256 TCP IPv4+IPv6 + 100 UDP, буфер 16 KiB × 2 стороны): `256/256` TCP, `100/100` UDP, `dns_hits=20`, `idle_poll=None` (нет пробуждений в простое), `VmRSS=25 040 KiB` (из них ~16 MiB — сами буферы обоих стеков в тесте).
  - Скорость 64 MiB TCP (1 поток, буфер 256 KiB, `CongestionControl::Cubic`):
    - MTU 1280 IPv4: `1 754.2 MiB/s` (`max_pkt=1280`)
    - MTU 1280 IPv6: `1 547.6 MiB/s` (`max_pkt=1280`)
    - MTU 1400 IPv4: `2 334.8 MiB/s` (`max_pkt=1400`)
  - Ограничения/замечания: нужен `set_any_ip(true)` + default route на свой IP; замер скорости/RSS gVisor в одном процессе не завершился (ReadContext завис в тестовом loopback-релее).
  - Повторить: `cd core-rs/smoltcp-proto && cargo run --release`.

## Этап 2
- config: перенесён (core-rs/src/config.rs), `cargo test` прошёл (9/9 golden + zip).
  Отличие: порт endpoint именем службы (host:https) не поддерживается.
  Заметка: `.gitignore` исключал `*.conf` — добавлено исключение `!core-rs/tests/golden/*.conf`.
- router: перенесён (`core-rs/src/router.rs`), `cargo test` прошёл (28/28 golden против Go `core/cmd/routergolden` + `DefaultPolicy` smart/awg_all/dpi_only + JSON roundtrip).
- doh (wire + cache): перенесён (`core-rs/src/doh.rs`), `cargo test` прошёл (2 unit-теста). Осталось: HTTPS/DoH транспорт, Smart DNS (`aidns.go`), plain DNS (`aiplain.go`).
- dpi, awg, netstack, tgws, probe, warpgen: не начаты.
