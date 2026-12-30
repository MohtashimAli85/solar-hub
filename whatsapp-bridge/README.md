# WhatsApp bridge

A tiny program that posts Solar Hub alerts to one WhatsApp group. It links to
your WhatsApp as a linked device (like WhatsApp Web), so there is no Business
account and no third-party service. Solar Hub calls it on `127.0.0.1`; nothing
is exposed to the network.

> It uses an unofficial protocol library (Baileys). WhatsApp doesn't allow
> this officially; a few alerts a day is very low volume, but the risk of the
> account being restricted is not zero. A linked device can read every chat on
> the account, so install only from this folder's lockfile (versions are pinned)
> and prefer a separate "bot" number if you ever get one.

## Run it on the phone (Termux)

1. Install Termux from [F-Droid](https://f-droid.org/packages/com.termux/) or its
   GitHub releases (not the Play Store build). Don't run `termux-setup-storage`.
2. In Termux:
   ```bash
   pkg install nodejs git
   git clone https://github.com/MohtashimAli85/solar-hub && cd solar-hub/whatsapp-bridge
   npm ci
   ```
3. Link WhatsApp. The phone can't scan its own QR code, so use a pairing code:
   ```bash
   GROUP_NAME="Home" PHONE=923001234567 npm start
   ```
   `GROUP_NAME` is the group's exact name; `PHONE` is your number with country
   code, digits only. In WhatsApp: **Settings → Linked devices → Link a device →
   Link with phone number instead**, then type the code shown. On first start
   the bridge also prints an **access token**; copy it.
4. Stop it (Ctrl+C) and start it normally: `GROUP_NAME="Home" npm start`.
5. In Solar Hub: **Settings → WhatsApp group alerts**. Paste the token (leave
   the address as is) and press **Save & send test**.

## Keep it running

Android stops background apps, so:
- Install **Termux:Boot** (same source as Termux) and put a script in
  `~/.termux/boot/solar-bridge.sh`:
  ```bash
  #!/data/data/com.termux/files/usr/bin/sh
  termux-wake-lock
  cd ~/solar-hub/whatsapp-bridge && GROUP_NAME="Home" node index.js >> bridge.log 2>&1
  ```
  (`chmod +x` it, and open Termux:Boot once.)
- Turn off battery optimization for Termux and Solar Hub; on Xiaomi, Samsung
  or Huawei also allow autostart and lock the apps in the recents list.

## Settings

| Variable | Meaning | Default |
|---|---|---|
| `GROUP_NAME` | Exact name of the WhatsApp group (required) | |
| `PHONE` | Your number, only needed to link the first time | |
| `PORT` | Local port | `8787` |
| `DATA_DIR` | Where the session and token are kept (private, mode 700) | `data` |

The token is in `data/token`. If WhatsApp logs the bridge out, delete
`data/session` and link again.

## Voice clips for the grid alerts

Solar Hub opens each group message with an icon (for example 🔌❌ Grid off) and,
for the two grid alerts, asks the bridge to follow the text with a short Urdu
voice clip ("light chali gayi hai" / "light aa gayi hai"). Clips are looked for
in this order, so a recording of your own wins:

1. `data/audio/grid_off.ogg` and `data/audio/grid_on.ogg` (yours)
2. `clips/grid_off.ogg` and `clips/grid_on.ogg` (built in, generated with the
   `ur-PK-UzmaNeural` Urdu text-to-speech voice)

`.ogg` (Opus) arrives as a playable voice message; `.mp3` and `.m4a` also work
but arrive as an audio file. To convert a recording to Opus:
`pkg install ffmpeg`, then `ffmpeg -i grid_off.m4a -c:a libopus -b:a 32k grid_off.ogg`.
With no file for an alert, only the text is sent. No restart is needed after
adding or replacing a clip.

## API

`POST /send` with `Authorization: Bearer <token>` and `{"title": "...", "body": "..."}`
(or `{"text": "..."}`); an optional `"clip": "grid_off"` adds the voice clip of that name. `GET /health` reports whether it is connected.
