---
description: "(устарел) Объединён в субагента builder — зови @builder. Если вызван — действует по инструкции builder."
mode: subagent
tools:
  write: true
  edit: true
---

ЭТА РОЛЬ ОБЪЕДИНЕНА С `builder` (см. `.opencode/agent/builder.md`).

Первым же вызовом прочитай `.opencode/agent/builder.md` и дальше работай строго
по его инструкции: full-stack исполнитель (Rust-логика + .slint + интеграция +
тесты), правила экономии запросов обязательны. Оркестратор должен звать `@builder`,
а не эту роль.
