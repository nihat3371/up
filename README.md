# UP!

A small Windows activity tracker. One ~4 MB exe that records which window you use and for how long, then shows it on a local web page. Nothing leaves your PC.

I built it to replace ActivityWatch on my own machine. It can import your ActivityWatch history, so you keep the old data.

## What it does

- Records the foreground app and window title every 2 seconds.
- Marks you AFK after 3 minutes without keyboard or mouse input. Audio playing (a video, a call) still counts as active.
- Shows a local page at http://127.0.0.1:5700:
  - **Day:** timeline with hover details, top apps, top window titles, time per category.
  - **Week / Month:** totals compared with the previous period.
  - **Last 14 days** at a glance.
  - **Search** over your whole history (app or title, `"exact phrase"`).
- Category rules you can edit from the page. Anything without a rule lands in "Uncategorized" so you can sort it.
- CSV export.
- Tray icon (Open, Pause 1 h, Quit) and an optional "Start with Windows" switch.
- Daily database backup, keeps the last 3.
- English and Turkish UI.

A day runs from 05:00 to 05:00, so a late night stays on the day it started.

## Install

1. Download `growthup.exe` from [Releases](../../releases).
2. Put it somewhere permanent (for example `%LOCALAPPDATA%\Programs\GrowthUp\`) and run it.
3. The page opens in your browser and the tray icon appears. Turn on "Start with Windows" on the page if you want it running all the time.

Data lives in `%LOCALAPPDATA%\GrowthUp` (`growth.db` plus `backups\`). Delete that folder to start fresh.

Windows SmartScreen may warn on first run because the exe isn't signed.

## Import from ActivityWatch

Keep ActivityWatch running and press "Import from ActivityWatch" on the page. UP! pulls the window and AFK buckets from `http://localhost:5600`. Running it again only adds what's new.

You can also import an exported file or database:

```
growthup.exe --import-aw path\to\aw-export.json
```

## Notes

- The built-in categories were tuned for my own usage, which is partly Turkish sites and apps. Add your own rules on the page; they take priority.
- Times use your PC's current UTC offset. If your country has daylight saving time, older days from the other half of the year can be shifted by an hour. Set `UP_TZ_OFFSET_SEC` (seconds east of UTC) to force an offset.
- The server only listens on 127.0.0.1.

## Command line

```
growthup.exe [options]
  --background        start without opening the browser (used by autostart)
  --port <n>          web page port (default 5700)
  --data <dir>        data folder (default %LOCALAPPDATA%\GrowthUp)
  --serve             web page only
  --no-tracker        don't record activity
  --no-tray           no tray icon
  --import-aw <file>  import an ActivityWatch export (.json or .db)
  --compute-days      recompute daily totals and exit
  -h, --help          full list
```

## Build from source

Needs Rust stable on Windows.

```
cargo build --release
cargo test --release
```

The exe ends up in `target\release\growthup.exe`. The web UI in `ui/` is embedded at build time.

## License

MIT
