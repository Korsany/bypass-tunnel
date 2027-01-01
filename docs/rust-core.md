# Ядро на Rust: состояние

## Пробуждения в простое (по коду, не замерено)
- В Go-ядре нет time.Ticker и постоянных опросов.
- Kotlin: watchdog AWG стоит при выключенном экране, keepalive отключается.
- android-rust: health-поток просыпается каждые 25 с и при выключенном экране
  (потом сразу continue). Кандидат на исправление: ждать события экрана.
- android-rust: UI-тикер 2 с останавливается в onPause.
- Внутренние таймеры amneziawg-go и рантайма Go не проверялись.

## Этап 0: замеры
`scripts/measure.sh size|mem|idle`. Скорость, задержку и время
включения/выключения снять вручную: 3 прогона, AWG и ciadpi отдельно.

## Этап 1
- AWG: awgtun, коммит 6992ff75. Проверен против amneziawg-go v3.1.20261221
  по loopback (plain, 1.0, 1.5, 2.0): рукопожатие и эхо 28–1420 байт.
  Не проверены: rekey, cookie, 3.x, потери, реальный сервер, Android.
  Повторить:
      cd core && go build -o /tmp/awgpeer ./cmd/awgpeer
      cd ../core-rs/interop && AWG_PEER=/tmp/awgpeer cargo run --release
- Замена gVisor (smoltcp): не начата.

## Этап 2
- config: перенесён (core-rs/src/config.rs), сверен с Go на tests/golden.
  Отличие: порт endpoint именем службы (host:https) не поддерживается.
- router, doh, dpi, awg, netstack, tgws, probe, warpgen: не начаты.
