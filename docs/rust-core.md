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

### AWG: `awgtun` (`6992ff75`) vs `amneziawg-go` (`v3.1.20261221`)
Проверен interop по loopback (`cargo +1.97.0 run --release`, т.к. `awgtun@0.12.0` требует `rustc 1.97`):
- `OK   plain WireGuard`
- `OK   AWG 1.0 (jc, s1-s2, h1-h4)`
- `OK   AWG 1.5 (+I1)`
- `OK   AWG 2.0 (s3-s4, ranges)`

Сравнение производительности и памяти (`core-rs/interop/src/bin/awgbench.rs`, `core/cmd/awgbench/main.go`, 1280 B IPv4):

| Реализация / режим | Handshake | Upload | Download | Пакеты (up / dn) | VmRSS (после hs / пик) | Бинарник (strip) |
| --- | ---: | ---: | ---: | --- | --- | ---: |
| `awgtun` in-proc plain-wg (100k) | `326 µs` | `953.6 MiB/s` (`781.2 kpps`) | `1000.6 MiB/s` (`819.7 kpps`) | `100000 / 100000` | `2 852 KiB` | `702 KiB` |
| `awgtun` in-proc awg-2.0 (100k) | `429 µs` | `989.0 MiB/s` (`810.2 kpps`) | `1012.6 MiB/s` (`829.5 kpps`) | `100000 / 100000` | `2 852 KiB` | `702 KiB` |
| `awgtun` UDP loopback plain-wg (50k) | `365 µs` | `233.9 MiB/s` (`191.6 kpps`) | `229.8 MiB/s` (`188.2 kpps`) | `50000 / 50000` | `3 072 KiB` | `702 KiB` |
| `awgtun` UDP loopback awg-2.0 (50k) | `354 µs` | `230.3 MiB/s` (`188.7 kpps`) | `234.6 MiB/s` (`192.2 kpps`) | `49902 / 49935` | `3 072 KiB` | `702 KiB` |
| `amneziawg-go` UDP loopback plain-wg (50k) | `1 072 µs` | `165.1 MiB/s` (`135.2 kpps`) | `169.4 MiB/s` (`138.8 kpps`) | `50000 / 50000` | `27 116 / 230 436 KiB` | `3.2 MiB` |
| `amneziawg-go` UDP loopback awg-2.0 (50k) | `1 754 µs` | `171.7 MiB/s` (`140.7 kpps`) | `175.7 MiB/s` (`144.0 kpps`) | `50000 / 50000` | `243 020 / 284 328 KiB` | `3.2 MiB` |

Примечания по AWG:
- Для `amneziawg-go` пиковый RSS (`230–284 MiB`) раздут burst-очередью `tuntest.NewChannelTUN()` и worker-пулами Go, но даже в покое после рукопожатия RSS составляет `27.1 MiB` против `3.1 MiB` у `awgtun`.
- В UDP loopback с дефолтными буферами сокетов `awgtun` на `awg-2.0` потерял `<0.2%` burst-пакетов (`49902/50000` и `49935/50000`).
- Не проверены: rekey, cookie, 3.x, потери на реальном сервере, Android (`aarch64-linux-android` на тулчейне `1.97.0` ещё не поставлен).
- Повторить:
      cd core && go build -o /tmp/awgpeer ./cmd/awgpeer
      cd ../core-rs/interop && AWG_PEER=/tmp/awgpeer cargo +1.97.0 run --release
      cargo +1.97.0 run --release --bin awgbench
      cd ../../core && go run ./cmd/awgbench

### TCP/UDP стек: `smoltcp 0.12.0` vs `gVisor` (`v0.0.0-20231202080848-1f7806d17489`)
Одинаковые условия (`core-rs/smoltcp-proto/src/main.rs` и `core/cmd/netbench/main.go`):
- Фиксированные буферы TCP: `256 KiB` (send & recv на обеих сторонах).
- Конкурентность: `256` TCP (IPv4+IPv6) + `100` UDP, буфер `16 KiB` на поток.
- Детерминированный `xorshift64` с одинаковыми seed для `c2p` и `p2c`, реальные таймеры задержки (`rtt_ms / 2` в каждую сторону).
- Объём: `16 MiB` при `0 ms / 0%`, `2 MiB` на сценариях с задержкой/потерями.
- `gVisor` тестирован с дефолтным для `core/pkg/netstack/engine.go` режимом `reno` (+ SACK + RACK). Дополнительно частично проверен `gVisor cubic` (`50ms/1%`: `0.20` up / `0.28` down; `50ms/3% up`: `0.10 MiB/s` — быстрее `smoltcp` не стал).

Память и конкурентность:
- Пустой старт: `smoltcp` `2 204 KiB` vs `gVisor` `9 976 KiB`.
- `256 TCP + 100 UDP` (`16 KiB` буферы): оба `256/256` TCP, `100/100` UDP, `dns_hits=20`; `VmRSS`: `smoltcp` `25 096 KiB` (`idle_poll=None`), `gVisor` `26 992 KiB`.
- Бинарник (x86_64): `smoltcp-proto` `536 KiB` (unstripped LTO) vs `netbench` (`gVisor`) `6.9 MiB`.

Скорость и число отправленных пакетов (`c2p`, `p2c` — дропы/всего):

| Сценарий (MTU, RTT, loss, dir) | `smoltcp (cubic)` | `smoltcp` пакеты (data dir) | `gVisor (reno+SACK+RACK)` | `gVisor` пакеты (data dir) |
| --- | ---: | ---: | ---: | ---: |
| 1280, 0ms, 0%, up (16 MiB) | `2127.58 MiB/s` (`0.01s`) | `0/13570` | `332.96 MiB/s` (`0.05s`) | `0/14339` |
| 1280, 0ms, 0%, down (16 MiB) | `2058.00 MiB/s` (`0.01s`) | `0/13569` | `299.10 MiB/s` (`0.05s`) | `0/14338` |
| 1400, 0ms, 0%, up (16 MiB) | `2385.67 MiB/s` (`0.01s`) | `0/12354` | `378.04 MiB/s` (`0.04s`) | `0/12803` |
| 1400, 0ms, 0%, down (16 MiB) | `2411.04 MiB/s` (`0.01s`) | `0/12353` | `296.90 MiB/s` (`0.05s`) | `0/12802` |
| 1280, 50ms, 0%, up | `3.18 MiB/s` (`0.63s`) | `0/1699` | `2.89 MiB/s` (`0.69s`) | `0/1795` |
| 1280, 50ms, 0%, down | `3.31 MiB/s` (`0.60s`) | `0/1697` | `1.63 MiB/s` (`1.22s`) | `0/1794` |
| 1280, 50ms, 1%, up | `0.44 MiB/s` (`4.60s`) | `32/2958` | `0.24 MiB/s` (`8.26s`) | `23/1820` |
| 1280, 50ms, 1%, down | `0.54 MiB/s` (`3.72s`) | `21/2893` | `0.32 MiB/s` (`6.27s`) | `14/1808` |
| 1280, 50ms, 3%, up | `0.43 MiB/s` (`4.70s`) | `98/3349` | `0.16 MiB/s` (`12.79s`) | `54/1855` |
| 1280, 50ms, 3%, down | `0.20 MiB/s` (`10.16s`) | `111/3708` | `0.14 MiB/s` (`13.80s`) | `62/1859` |
| 1280, 150ms, 1%, up | `0.38 MiB/s` (`5.33s`) | `32/2958` | `0.08 MiB/s` (`23.98s`) | `23/1818` |
| 1280, 150ms, 1%, down | `0.43 MiB/s` (`4.66s`) | `21/2893` | `0.12 MiB/s` (`17.37s`) | `14/1808` |
| 1280, 150ms, 3%, up | `0.27 MiB/s` (`7.42s`) | `101/3386` | `0.05 MiB/s` (`36.83s`) | `53/1852` |
| 1280, 150ms, 3%, down | `0.33 MiB/s` (`6.09s`) | `106/3484` | `0.05 MiB/s` (`42.37s`) | `62/1865` |
| 1400, 150ms, 3%, up | `0.24 MiB/s` (`8.41s`) | `98/3340` | `0.06 MiB/s` (`32.96s`) | `46/1653` |
| 1400, 150ms, 3%, down | **TIMEOUT 60s** (`1.56/2 MiB`; отд. прогон `0.13 MiB/s`, `15.88s`) | `75/2546` (отд.: `107/3558`) | `0.05 MiB/s` (`38.95s`) | `58/1668` |

### Честный вывод по `smoltcp 0.12.0`
**`smoltcp 0.12.0` «из коробки» НЕ готов заменить `gVisor` без патчей или оценки рисков**, несмотря на то что по wall-clock скорости он выглядит в 1.4–5.4× быстрее `gVisor`:
1. **В `smoltcp-0.12.0/src/socket/tcp/congestion/cubic.rs` не уменьшается `cwnd` при потерях.** `on_retransmit()` и `on_duplicate_ack()` меняют только `ssthresh = cwnd >> 1` и `w_max`, оставляя `cwnd` прежним. Отсюда и «высокая» скорость на потерях.
2. **Нет sender-side SACK и Go-Back-N на ретрансмиссии.** На RX `smoltcp` шлёт 1 SACK-блок, но на TX входящие `sack_ranges` не обрабатываются, а по таймеру делается `self.remote_last_seq = self.local_seq_no`. Итог: **1.7–2.3× лишних пакетов** в канале (`2893–3708` против `1808–1865` у `gVisor`). На мобильной сети и туннеле это двойной перерасход трафика и удар по перегруженному каналу.
3. **Нестабильность на высоких задержках и потерях:** в полном прогоне `mtu=1400, 150ms, 3%, down` `smoltcp` залип и упёрся в `60s` таймаут (в изолированном прогоне дошёл за `15.88s`, но всё равно с `3558` пакетами).
4. **Плюсы `smoltcp` реальны:** старт RSS в 4.5× ниже (`2.2` vs `10.0 MiB`), бинарник меньше на порядок (`~0.5 MiB` vs `~7 MiB`), `idle_poll=None`, и на чистом канале (`0–50ms / 0%`) он легко быстрее `gVisor`.
5. **Вывод для `netstack`:** либо патчить `smoltcp` (исправить `cwnd` в `Cubic`/выбрать `Reno`, либо проверить актуальную версию `smoltcp` / альтернативный стек с полноценным SACK), либо сначала осознанно взвесить компромисс с `gVisor` (в котором SACK+RACK работают честно: ~`1.00×` трафика на потерях, но сам `gVisor` даёт лишь `0.05–0.32 MiB/s` при `256 KiB` буфере и `50–150ms / 1–3%`).

Повторить:
    cd core-rs/smoltcp-proto && cargo run --release
    cd ../../core && go run ./cmd/netbench -cc=reno

## Этап 2: все модули перенесены + первый pure-Rust APK
- `config.rs`: `cargo test` (9/9 golden + zip). Отличие: порт endpoint именем службы (`host:https`) не поддерживается.
- `router.rs`: `cargo test` (28/28 flow golden + 8/8 JSON parse golden против Go).
- `doh.rs` + `doh_client.rs` + `http.rs` + `net.rs`: wire + кэш (golden против Go) + HTTPS/DoH (`rustls` + `ring` + `webpki-roots`, без `tokio`/`reqwest`), `AiSwitcher`, `plain_then_doh`, UDP+TCP stub.
- `awg.rs`: `awgtun@0.12.0` (`rev=6992ff75`, `rustc 1.97.0`) без второго встроенного TCP-стека, `Condvar`-парковка keepalive во сне.
- `dpi.rs` + `build.rs`: встроенный C `ciadpi_bridge` через `cc`, пресеты, `SCM_RIGHTS` protect-сокет, `verify_preset`/`auto_select`.
- `probe.rs` + `warpgen.rs`: HTTP/SOCKS5-проверка сервисов, автоподбор DPI, генератор Cloudflare WARP `.conf`.
- `tgws.rs`: MTProto obfuscated2 (`aes`/`ctr`/`sha2`), WebSocket-пул, Happy-Eyeballs, однопоточный `poll()`-мост.
- `netstack_helpers.rs` + `netstack.rs`: прямой L3 NAT в `AwgTunnel` (без двойной терминации TCP) + DNS:53 перехват + `xray-smoltcp 0.14.4` (`Reno + IW10 + ABC + set_loss_recovery(true)`).
  - Промежуточный замер `xray-smoltcp 0.14.4` (`Reno+IW10+ABC+SACK`, 256 KiB): `0ms/0%` `3346–3620 MiB/s` (`173–179` ACK-ов), `50ms/1% up`: `22/1784` (vs `gVisor`: `23/1820`), `50ms/3% up`: `51/1822` (vs `gVisor`: `54/1855`), `150ms/1% up`: `22/1784` (vs `gVisor`: `23/1818`). Go-Back-N устранён полностью.
- `engine.rs` + `android-rust/java/core/*` + `android-rust/rust/src/core_jni.rs` + `android-rust/build-rustcore.sh`: drop-in замена `core.aar` и `libgojni.so`.

### Сравнение размеров APK (`v1.5.1`, arm64-v8a)
| Сборка | APK | `classes.dex` | Нативная библиотека |
| --- | ---: | ---: | ---: |
| Kotlin + Go (`v1.5.1-arm64.apk`) | `6 215 206` Б | `1 692 276` Б | `libgojni.so`: `11 075 000` Б |
| Rust UI + Go (`v1.5.1-rust-arm64.apk`) | `4 708 655` Б | `113 968` Б | `libgojni.so`: `11 075 000` Б + `libbypass_rust.so`: `897 720` Б |
| **Rust UI + pure-Rust core (`v1.5.1-rustcore-arm64.apk`)** | **`1 550 568` Б** | **`104 444` Б** | **`libbypass_rust.so`: `2 497 600` Б** (0 Б Go) |

Не проверено на реальном устройстве (`adb` без телефона): старт VPN, `protect(fd)`, L3 NAT через AWG (IPv4/IPv6), скорость/ОЗУ в реальной сети, переключение Wi-Fi↔LTE, `ciadpi`, `tgws`, `Smart DNS`, `speedTestAWG`.
