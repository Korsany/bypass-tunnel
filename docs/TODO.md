# Backlog / Ideas

## Antigravity (на потом, ориентировочно v2.0)

Сетевой маршрутизации + smart DNS (`cloudcode-pa.googleapis.com`, `daily-cloudcode-pa.googleapis.com`, `aicode.googleapis.com`, `antigravity-unleash.goog`, `antigravity.google` и др.) недостаточно — Google также отдаёт клиенту проверку региона/элигибельности.

Референс: `https://github.com/confeden/AI-Unlocker` (`src/patch_binary.rs`).

Что делает патчер в AI-Unlocker (оба изменения той же длины, обратимые побайтово, без изменения смещений/PE):
1. Переименовывает protobuf-поля `ineligible` / `ineligible_tiers` в нативных бинарниках `language_server` и `agy` (и дескриптор, и Go struct tag — чтобы JSON ответа не триггерил гейт региона).
2. Опционально переименовывает переменную прокси `HTTPS_PROXY` → `AG_LS_PROXY` (нам не обязательно, т.к. есть глобальный TUN, но может пригодиться для точечной изоляции).

Идея реализации (когда вернёмся):
- Вынести в отдельный opt-in тумблер внутри блока «ИИ-программы» на ПК (Linux/Windows).
- Бэкап/обратимый откат, проверка блокировки файла и версии (в т.ч. `Global\AGUnlocker.Patch.*`-подобный лок на Windows).
- Проверить отдельно Antigravity 2.0, IDE, CLI (`agy`) и расширение VS Code.
