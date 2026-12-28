# Bypass Tunnel для ПК (шаблон)

- `core/cmd/bypassd` — фоновый демон на Go и CLI-клиент (основа для TUI).
- `core/desktop` — TUN, маршруты и защита сокетов для Linux и Windows.
- `desktop/gui` — окно на Rust + Slint, программный рендерер, без таймеров в простое.

## Linux

```sh
(cd core && go build -trimpath -ldflags="-s -w" -o bypassd ./cmd/bypassd)
sudo core/bypassd serve              # без sudo работает только режим прокси
core/bypassd ctl up                  # DPI (SOCKS5 :1080) и прокси Telegram
core/bypassd ctl up -tun             # весь трафик системы
core/bypassd ctl up -conf wg.conf    # AmneziaWG
core/bypassd ctl down
core/bypassd ctl scan                # что уже запущено из других средств обхода
sudo core/bypassd ctl stop zapret    # остановить по id из scan (демон тоже от root)
(cd desktop/gui && cargo run --release)   # нужны Rust 1.92+, pkg-config, libfontconfig-dev
```

## Windows (не проверено на реальной системе)

Нужны MinGW-w64 (CGO) и `wintun.dll` с wintun.net рядом с `bypassd.exe`.
Перед первой сборкой: `cd core && go mod tidy`. Демон запускать от администратора.

## Протокол

TCP `127.0.0.1:47811`, одна строка JSON на запрос и на ответ. Токен лежит в файле,
пути описаны в `tokenPath` (`cmd/bypassd/main.go`) и `token_path` (`gui/src/ipc.rs`).

## Чего ещё нет

- Правил по приложениям и списков сайтов (действует политика `smart` по умолчанию).
- Службы systemd / Windows, трея, автозапуска, установщика, полноценного TUI.
- Windows: DPI вместе с TUN (ciadpi не умеет защищать сокеты), проверки loopback
  с `IP_UNICAST_IF`.
- Linux без systemd-resolved: если DNS в локальной сети, он идёт мимо туннеля.
- Смены сети на лету: после перехода на другой адаптер переподключитесь.

## Права и обновления

- От root на Linux запускается только `/usr/local/lib/bypass-tunnel/bypassd`. Сборка с
  `--features embed-linux` ставит его сама; иначе:
  `sudo install -Dm755 core/bypassd /usr/local/lib/bypass-tunnel/bypassd`.
- Root-демон хранит настройки в `/var/lib/bypass-tunnel/<uid>` и при первом запуске
  копирует туда пользовательские. На Windows это `Program Files\BypassTunnel\data`.
- Файлы по путям от клиента root-демон читает и пишет с правами пользователя.
- Обновление ставится только из релизов проекта и только при совпадении SHA-256.

## zapret2 (Linux и Windows)

Работает вместо туннеля: не нужны ни прокси, ни TUN. Нужны root/администратор,
на Linux ещё `iptables` и модуль `nfnetlink_queue`.

```sh
sudo core/bypassd serve
core/bypassd ctl zapret_install   # официальный релиз zapret2, версия и SHA-256 зафиксированы
core/bypassd ctl zapret_pick      # подбор стратегий; ход и результат: ctl zapret_status
core/bypassd ctl zapret_up        # включить найденное для текущей сети
core/bypassd ctl down
```

Подбор: сначала проверяется, что открывается без обхода; затем каталог стратегий
(на Linux по 8 параллельно), лучшие перепроверяются. Победитель выбирается отдельно для
YouTube, googlevideo и Discord и запоминается для каждой сети.

Ограничения: стратегия для QUIC фиксированная и не подбирается; скорость видео не
измеряется; подмена DNS не обходится; на Windows не проверено, подбор там последовательный.
