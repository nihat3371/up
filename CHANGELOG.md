# Changelog

## 0.1.0 (2026-12-07)

First stable base of UP! (Rust rewrite of Growth Up).

- Single ~4 MB exe: tracker (2 s poll, AFK after 3 min, audio counts as activity), local web page on 127.0.0.1:5700, tray icon, autostart.
- ActivityWatch import (REST or export file).
- Views: Day (timeline with hover details, top apps, top titles, categories), Week, Month (vs previous period), last 14 days.
- Full-history search, user category rules, "Uncategorized" card, CSV export, EN/TR.
- Daily automatic DB backup (keeps 3).
- Timezone taken from the system clock (override: UP_TZ_OFFSET_SEC).
- Robustness: parallel request handling with backpressure, serialized recomputes, page retries with backoff, UI errors logged.
- 17 review findings fixed. 32 tests.
