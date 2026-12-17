# Geyser remote (ESP32)

An ESP32 next to the geyser sends its IR remote codes. Solar Hub talks to it
over Wi-Fi (`src-tauri/src/geyser/`).

## Wiring

| ESP32 pin | Goes to |
|---|---|
| D25 | 1 kΩ → base of a C945 (NPN) |
| VIN (5 V) | 2 × 47 Ω in parallel → IR LED → IR LED → C945 collector; emitter → GND (about 95 mA) |
| D34 | IR receiver OUT |
| D33 | IR receiver VCC (driven high in `setup`) |
| GND | receiver GND, transistor emitter |

## HTTP

| Request | Does |
|---|---|
| `POST /press?button=power\|800\|1200\|up\|down\|<learned>` | Sends that button |
| `POST /send?protocol=&code=&bits=` | Sends any code |
| `GET /buttons` | Built-in and learned buttons |
| `POST /learn?name=` | Learns a remote button within 15 s |
| `POST /forget?name=` | Forgets a learned button |
| `POST /wifi` (form `ssid`, `password`) | Saves a new Wi-Fi network and reconnects |
| `GET /status` | wifi_connected, wifi_ssid, ip, rssi, uptime, last button sent and last code heard, auto-off state |
| `POST /auto-off?buttons=800\|1200\|800,1200&minutes=2..120` | Arms the auto-off timer, or renews it |
| `POST /auto-off/cancel` | Cancels the auto-off timer |
| `/update` | Firmware upload (user `admin`, `OTA_PASSWORD`) |

It also answers as `geyser.local`, and `/` is a page with the buttons and a Wi-Fi form.

The Wi-Fi comes from the last one saved on the board, or from `secrets.h` the first time. The board always runs a setup network, `geyser-setup` (password `geyser-setup` unless `SETUP_AP_PASSWORD` is defined), at `http://192.168.4.1`. Connect to it to change Wi-Fi when the router changes.

On the panel every button toggles: On/Off, and 800 and 1200 one element each
(both is 2000 W). 800 and 1200 do nothing while the geyser is off. There is no
2000 button, because pressing it after 800 switches 800 off.

## Auto-off timer

A safety net for when the app dies (for example the Mac shuts down in an outage) while the geyser runs on the battery. The app arms it only after it has checked the load and knows those elements are on. The board cannot see the geyser, so it never guesses: when the time is up it presses exactly the armed buttons once and clears the timer. It never presses Power.

- Arm again before it runs out to renew. The same buttons renew in RAM only; flash is written only when the armed buttons change.
- Pressing 800, 1200 or Power through `/press` or `/send`, or hearing any of them from the family's remote, drops that element from the timer (Power drops both). An IR frame the board cannot decode drops both only if it has at least 60 raw entries (a full NEC frame is about 68, so this is a garbled remote press); shorter bursts from sunlight or lamps and NEC repeat frames are ignored. The board's own IR is ignored for 1.5 s after each send.
- The timer is saved. After a reboot with it armed, the board waits 5 minutes for the app to renew or cancel (`auto_off_from_boot` is true), then presses. It works without Wi-Fi.
- The press is saved as "firing" before the IR is sent. If the board dies around it, the next boot does not press again and reports `last_auto_off_outcome` `interrupted` (the press may or may not have happened, so check the load).
- Sending takes about 1 s for both buttons (600 ms apart).

`/status` adds: `auto_off_supported` (true), `auto_off_armed`, `auto_off_buttons` (`""`, `800`, `1200` or `800,1200`), `auto_off_s_left` (null when not armed), `auto_off_from_boot`, `auto_off_dropped`, `last_auto_off_buttons`, `last_auto_off_s_ago` (null if none or before the last reboot), `last_auto_off_outcome` (`""`, `pressed` or `interrupted`). `auto_off_dropped` lists the buttons dropped as stale (`""`, `800`, `1200` or `800,1200`). It is saved, and cleared by the next arm or cancel, so the app can tell "dropped" from "never armed". Armed false with `auto_off_dropped` empty and no new `last_auto_off_*` means it was cancelled or never armed.

Host test: `g++ -std=c++17 -o /tmp/auto_off_test test/auto_off_test.cpp && /tmp/auto_off_test`

## Build and upload

1. Copy `geyser_remote/secrets.example.h` to `geyser_remote/secrets.h` and fill it in.
2. Install the `esp32` core and the `IRremoteESP8266` library (2.9.0) in arduino-cli.
3. First time, over USB:
   `arduino-cli compile --upload -p /dev/cu.usbserial-XXXX --fqbn esp32:esp32:esp32:UploadSpeed=115200 geyser_remote`
4. After that, over Wi-Fi: `./ota_upload.sh [host]` (default `192.168.1.100`).
