# Proposal: Tuya smart breakers and devices

**Status:** Phases 1–3 implemented (Switches tab, `src-tauri/src/tuya/`). Extras done: power metering, run-for countdowns, battery cut-off, activity log, schedule "waiting" notes, switch-off when the grid fails, per-device energy and cost (sampled every 5 min while the app runs), and running your existing Smart Life tap-to-run scenes. Deliberately skipped: custom scenes (use Smart Life), LAN mode, Pulsar push, phone-remote access. Possible later: push plain schedules to Tuya cloud timers so they run with the app closed. Untested against a real account.

## Why

Water pump, geyser and other loads are switched from the Tuya / Smart Life app,
separately from Solar Hub. Solar Hub knows the battery, solar forecast and
planned loads, but can only *advise*. Controlling Tuya breakers directly closes
that loop.

## Decision: Tuya Cloud OpenAPI, not a custom protocol

| Option | Verdict |
|---|---|
| Tuya Cloud OpenAPI (iot.tuya.com project linked to the Smart Life/Tuya account) | **Chosen.** Signed REST (HMAC-SHA256): list devices, read status, send commands. |
| Local LAN protocol (tinytuya/tuyapi, local keys) | Later, optional: faster/offline but brittle. |
| Tuya Pulsar/MQTT push | Later, optional: live status without polling. |

`reqwest`, `hmac`, `sha2`, `hex` are already dependencies; no new crates.
Access ID/Secret go in the keychain; region and linked uid in the store.

## Scope

### Phase 1 – Link, list, status, on/off
- Settings → **Tuya**: region, Access ID, Access Secret, linked uid, "Check connection".
- Rust `tuya` module: token fetch/refresh, request signing, `list_devices`,
  `get_status`, `set_switch`.
- **Devices** tab: add a Tuya device from the discovered list, name, rated watts,
  live on/off toggle, power/energy when the breaker reports them.
- A planned load (water motor, geyser…) can use a Tuya device as its control.

### Phase 2 – Scheduler
- Per-device schedules: time, days of week, on/off, optional duration, and
  one-off countdowns. Run by the app's runner, logged and notified.
- Limitation: only fires while the app runs; missed runs are reported, not replayed.

### Phase 3 – Smart scheduling
- "Only if solar is good": at start time run only if forecast surplus ≥
  device watts × duration and battery ≥ floor; else skip or slide to the best
  window before a latest-start time. Reuses the existing forecast/load planner.

### Extras
Energy history and cost, max run time, battery-floor and grid-outage cut-offs,
overload/offline alerts, groups/scenes.

## Risks
- Tuya free cloud tier limits/renewal; poll gently (30–60 s, only while visible).
- DP codes vary (`switch_1`, `switch`…); resolve from device spec.
- App-side scheduler needs the app running.

## Testing
Unit tests for request signing, DP-code resolution and schedule/solar-gate logic.
