# bypass-tunnel

Минималистичное быстрое Android-приложение (задел под Windows/Linux) для обхода блокировок:
- **AmneziaWG v1 / v1.5 / v2** (`amneziawg-go`) с импортом `.conf` и `.zip`
- **Userspace DPI-desync** (`ciadpi` / ByeDPI через CGo)
- **tg-ws-proxy** (встроенный WebSocket-прокси для Telegram DC)
- **DoH-резолвер** + **Auto-Probe** (автоподбор рабочих стратегий под TG, YouTube, Claude, Gemini)

Стек: Go Core (`gomobile` / `c-shared`) + C (`ciadpi`) + Kotlin / Material 3 XML.

Подробности архитектуры и контекст сетапа: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

Поддержать проект: [DonationAlerts](https://www.donationalerts.com/r/korsanys).
