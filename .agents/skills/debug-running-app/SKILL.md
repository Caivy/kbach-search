---
name: debug-running-app
description: Inspect the running Kbach Search app on Windows through its log, span stats, UI-stall watchdog and local debug endpoint. Use when the app is slow, frozen or stuck, when you need timings for a query, index run or preview, or when you need to drive it (summon, type a query, screenshot) without a keyboard.
---

# Debug the running app

The log is `%LOCALAPPDATA%\kbach-search\logs\launcher.log`. Spans and the watchdog always run. The HTTP endpoint runs only when asked.

## Start in debug mode

1. Quit the tray instance (tray icon, Quit, or `taskkill /im kbach-search.exe`). A second launch only summons the first instance and exits, so its `--debug` is ignored.
2. Run `"%LOCALAPPDATA%\Programs\Kbach Search\kbach-search.exe" --debug` (port 47821), or set `KBACH_DEBUG=<port>` first for another port.
3. Done when the log has `debug server listening on 127.0.0.1:47821`. It binds 127.0.0.1 only.

Debug mode also logs every span, not only those of 100 ms or more.

## Endpoints

| Route | Does |
| --- | --- |
| `GET /status` | version, pid, uptime, `ui_heartbeat_age_ms`, `active_spans`, `stats` per span, recent `stalls`, `process` memory and CPU, `app` (launcher visibility, query, index status, device) |
| `POST /summon`, `POST /hide` | show or hide the launcher, as the tray's Open does |
| `POST /query?q=<percent-encoded>` | show the launcher, type `q` into it and run its search; returns at once |
| `GET /screenshot?window=launcher\|bar\|options` | writes `screenshot-<unix-ms>.png` beside the log, returns its `path` |

```sh
curl -s http://127.0.0.1:47821/status
curl -s -X POST http://127.0.0.1:47821/summon
curl -s -X POST -G --data-urlencode "q=ការប្រជុំ" http://127.0.0.1:47821/query
curl -s "http://127.0.0.1:47821/screenshot?window=launcher"
```

A 503 `{"error":"ui thread busy","heartbeat_age_ms":..}` means the UI thread did not run the action within 2 s. That is the finding: the UI thread is stuck. Read `active_spans` from `/status`, which answers without the UI thread.

## Read the log

Each line is `<local time+offset> +<uptime>s [<thread>] <message>`. Threads: `main` (UI), `search`, `preview`, `index`, `index-progress`, `live-sources`, `bar-walk`, `keyboard-hook`, `debug-watchdog`, `debug-http`.

- `span name=<name> ms=<ms> detail=<detail>`: one finished piece of work. Names: `startup` (run to first show), `summon`, `search.open`, `search.keyword`, `search.meaning` (detail is the query; the model loads inside the first `search.meaning`), `preview.load` (detail is the path), `ui.show_rows`, `ui.show_preview`, `index.run`, `bar.walk`.
- `index stage <Stage>`: the index run moved to a new stage.
- `stall ui begin age_ms=.. ui_spans=[..] active=[..]`: the UI thread missed heartbeats for over 400 ms. `ui_spans` is what it was inside. `active` is every open span on every thread.
- `stall ui end ms=..`: how long the UI thread was blocked. A stall with no `ui_spans` while a folder picker, the tray menu or a window drag was open is Windows' modal loop, not app work.
- `slow name=.. thread=.. ms=..`: a span still open after 2 s, logged once. A worker stuck there never logs its `span` line.

## Recipe: a slow query

1. Start in debug mode and wait for `index_status` in `/status` to settle.
2. `POST /query` with the query, then poll `/status` every 200 ms until `active_spans` holds no `search.*`.
3. Read `stats` for `search.keyword`, `search.meaning`, `ui.show_rows`, `preview.load`: `last_ms` is this query, `p95_ms` and `max_ms` show whether it is typical.
4. Grep the log for `stall ui` and `slow ` after the query. A stall whose `ui_spans` names `ui.show_rows` or `ui.show_preview` is UI-thread work. A `slow` on `search` or `preview` with no stall is a stuck worker.
5. Report the span, its thread and the numbers, with the log lines as evidence.
