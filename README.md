<h1 align="center">cooler-lcd</h1>

<p align="center">
  Turn your Thermalright Vision cooler into a live Linux dashboard.<br>
  See temperatures, plan usage, air traffic and album art in your Omarchy theme.
</p>

<p align="center">
  <img src="docs/rig.jpg" width="280" alt="The dashboard on a Phantom Spirit 120 Vision inside a white PC case">
</p>

`cooler-lcd` drives the **480 × 480 Thermalright Vision USB display**
(`87ad:70db`), including the Phantom Spirit 120 Vision. It runs as a user
service, follows Omarchy theme changes live and accepts commands from
scripts and keybindings. You can use it in place of TRCC.

[Install](#install) · [Configure screens](#configure-screens) · [Controls](#controls) · [Send messages and images](#send-messages-and-images) · [Troubleshooting](#troubleshooting)

## Screens

<table>
  <tr>
    <td valign="top" width="50%">
      <p align="center">
        <img src="docs/dashboard.jpg" width="360" alt="Clock and date over CPU and GPU temperatures with their trends, memory use and GPU power">
      </p>
      <b><code>dashboard</code></b> shows the time and date, CPU and GPU
      temperatures, memory use and GPU power. Each temperature has its load
      above it and its last ten minutes below. Its tile turns yellow at 70°
      and red at 80°.
    </td>
    <td valign="top" width="50%">
      <p align="center">
        <img src="docs/usage.jpg" width="360" alt="Claude session usage at 72% with its weekly limits and other agents below">
      </p>
      <b><code>usage</code></b> puts your most-used agent first, with the
      percentage spent and time until reset. The notch on the bar shows
      where you'd be at an even pace. Other limits and agents follow below,
      each tile filled as far as its limit is used.
    </td>
  </tr>
</table>

**`radar`** plots live flights around Reykjavík and Keflavík by default.
Trails show where each aircraft has been. A vector shows where it's headed.
Labels give the callsign, altitude in hundreds of feet, climb or descent
and ground speed. Arrivals and departures include the airport and runway.
Where labels would collide, the less important aircraft shows only its blip.

**`music`** fills the display with album art, title, artist and track
progress. It joins the rotation while music plays and stays for 30 seconds
after a pause. It works with MPRIS players such as Spotify, VLC, supported
browsers and mpv with `mpv-mpris`.

## Install

Check for the display with `lsusb -d 87ad:70db` (from `usbutils`). The steps
below assume Linux with systemd and udev, a current Rust toolchain, and
fontconfig with at least one usable font. Without Omarchy, the app uses
Tokyo Night colors and a system font.

Only one program can drive the panel. If you use TRCC, stop it with
`trcc kill` and disable its login entry before starting the service.

```sh
git clone https://github.com/kristjaningi/cooler-lcd.git
cd cooler-lcd
cargo install --locked --path .
sudo install -m 644 dist/70-cooler-lcd.rules /etc/udev/rules.d/
sudo udevadm control --reload
sudo udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor=87ad --attr-match=idProduct=70db
install -Dm644 dist/cooler-lcd.service ~/.config/systemd/user/cooler-lcd.service
systemctl --user daemon-reload
systemctl --user enable --now cooler-lcd
systemctl --user status cooler-lcd
```

The udev rule grants the active local user access and disables USB
autosuspend for this display. The [service](dist/cooler-lcd.service)
expects the binary at `~/.cargo/bin/cooler-lcd`. Make sure `~/.cargo/bin`
is on your `PATH` for the commands below.

**Try it without a cooler.** From the checkout, run
`cargo run --locked --release -- --screen dashboard --preview dashboard.jpg`.
This renders a JPEG without opening the USB device or starting the service.

## Configure screens

**The default is `dashboard` only.** To use the other screens, add them to
`screens` in `~/.config/cooler-lcd/config.toml` (under `$XDG_CONFIG_HOME` if
set). Create the directory if needed. Every setting is optional.
See [the sample config](dist/config.toml) for the defaults.

This example rotates through dashboard, usage and music, with radar ready
to enable on demand.

```toml
screens = ["dashboard", "usage", "radar", "music"]
off = ["radar"]
rotate_seconds = 15
rotate_bar = true

[radar]
heading = 0
center = [64.05, -22.25]

[night]
schedule = "22:00-07:00"
brightness = 0.6
```

Apply changes with `systemctl --user restart cooler-lcd`. If the file
fails to parse, the service logs the error and uses the defaults.

- **Rotation** follows the order in `screens`. The bottom bar fills as the
  next screen approaches. Set `rotate_bar = false` to hide it. Music keeps
  its own track progress bar.
- **Radar** uses `[latitude, longitude]` for the center. Set `heading` to
  the compass bearing you face when looking at the panel so aircraft to
  your right appear on the right. Zero puts north at the top.
- **Night mode** accepts a local time range, `"never"` or `"sunset"`.
  Sunset to sunrise uses the radar center even when radar is off.
  Set `brightness` from 0.2 to 1.0. The default keeps highlights at 60%
  and dims backgrounds more. Light themes switch to a dark palette at night.

## Controls

Run commands as the same user as the service. For `show`, `on`, `off` and
`toggle`, use a name from `screens`. These examples use the configuration above.

```sh
cooler-lcd next                 # advance or dismiss an overlay
cooler-lcd show radar           # show once, even if switched off
cooler-lcd on radar             # enable and show
cooler-lcd off radar            # skip in rotation and alerts
cooler-lcd toggle radar         # switch and print the new state
cooler-lcd snapshot panel.jpg   # save the last frame sent over USB
cooler-lcd night                # check the current mode
cooler-lcd night on             # dim now
cooler-lcd night off            # keep bright
cooler-lcd night auto           # resume the schedule
```

Keep at least one screen enabled. Changes made with `on`, `off` and
`toggle` last until the service restarts. Night overrides last until the
next scheduled change or `night auto`.

### Timers

<p align="center">
  <img src="docs/timer.jpg" width="240" alt="Countdown ring with 17 minutes 14 seconds remaining and a finish time under it">
</p>

```sh
cooler-lcd timer 25m
cooler-lcd timer stop
```

A running timer holds the panel and blocks `next` and `show` from changing
screens. Time spent asleep counts. At zero the display starts counting up
until you dismiss it with `next` or `timer stop`.

### Send messages and images

```sh
cooler-lcd flash "Build passed" --color '#22c55e' --icon '+' --for 10s
cooler-lcd image "reports/build chart.png" --for 30s
cooler-lcd flash "Deployment needs attention" --until-next --wait
cooler-lcd next
cooler-lcd flash -- "--literal text"
```

Messages and images stay for one rotation by default. Use `--for` for a
fixed duration or `--until-next` to hold until dismissed or replaced.
Timers and `--for` accept lengths from one second to 24 hours, including
`90s`, `25m` and `1h30m`. Bare numbers mean minutes.

**Delivery.** By default the command returns when the service accepts the
content. Add `--wait` to wait for the first successful USB write. Display
time starts with that write, even after a disconnect. A new submission
replaces the previous one. A waiting command fails if its content is
dismissed or replaced before delivery. A write already in progress
determines the result.

**Messages** can contain up to 1,024 bytes. Choose an accent color with
`--color '#rrggbb'` and an icon of 1–4 printable characters supported by
your font with `--icon`. Use `--` before text that starts with a dash.

**Images** must be local regular files up to 10 MiB and 4,096 pixels per
side. JPEG, PNG, WebP, GIF, BMP, ICO and TIFF are supported. The service
applies EXIF orientation, centers and crops to fill the panel, and draws
transparency over black. Animations show the first frame. You can remove
the file once the service accepts it.

### What takes priority

- **Alerts** bring a screen forward for one rotation. The dashboard alerts
  at 85 °C on either CPU or GPU and resets below 75 °C. Usage alerts at
  90% of a current plan limit. Radar flags emergency squawks and Icelandair
  approaches when it has recent traffic data. Simultaneous alerts take
  turns. A condition must go unseen for ten minutes to trigger again.
- **Timers** pause rotation and hold new alerts until they end. Messages
  and images can cover a timer. `next` dismisses the overlay while the
  timer keeps counting. When the timer expires, it clears the overlay.
- **Away mode** shows a dim clock and date when Hyprland locks or all
  monitors turn off. Timed messages, timed images and running timers
  remain visible. Held content and expired timers wait behind the clock.
  You can dismiss them with `next`, but screen changes wait until you
  return.

## Data sources

| Screen | Where the data comes from |
| --- | --- |
| Dashboard | Linux hwmon (`k10temp` or `coretemp`) and `/proc`. GPU temperature, load and power require NVIDIA NVML. [Sensors](src/screens/sensors.rs) refresh every 3 seconds and retry missing sensors every 30 seconds. |
| Usage | [Local JSON records](src/screens/usage/) from Omarchy's Agents widget in `~/.local/state/omarchy/agents/usage/`. No separate credentials or network requests. Failed refreshes and records older than 45 minutes appear dimmed. |
| Radar | [adsb.fi](https://adsb.fi) community ADS-B data for personal, non-commercial use. Requests use coordinates rounded to 0.1°. The [radar](src/screens/radar/) polls every 10 seconds while visible and for 20 seconds afterward. Coastline data comes from Natural Earth and runways from OurAirports. |
| Music | [MPRIS](src/screens/music/) via `busctl` on the session bus. Players are checked every 2 seconds while visible and every 5 seconds otherwise. Art can come from a local file, an inline data URL or the web. |

Music and radar stop polling when switched off, while you're away or when
the panel disconnects. [Theme changes](src/theme.rs) are detected through
`~/.local/state/omarchy/current/theme/colors.toml` and
`~/.config/fontconfig/fonts.conf`.

## Troubleshooting

```sh
journalctl --user -u cooler-lcd -f
```

- **Panel stuck on the Thermalright logo?** Check the USB ID, udev rule
  and service logs. Make sure TRCC hasn't restarted at login. Check
  `~/.config/hypr/autostart.lua` and `~/.config/autostart/trcc.desktop`.
- **Commands can't connect?** Check `systemctl --user status cooler-lcd`.
  The [control socket](src/control.rs) lives at
  `$XDG_RUNTIME_DIR/cooler-lcd.sock`. Without `XDG_RUNTIME_DIR`, the
  display can run but commands are unavailable.
- **Snapshot failed?** Wait for a successful frame on the current USB
  connection and let any earlier snapshot finish. Use a UTF-8 path
  without line breaks or trailing whitespace.
- **Preview looks different?** A preview starts with no sensor history.
  Use `cooler-lcd snapshot panel.jpg` for the live chart and current dimming.

## Development

```sh
cargo test --locked
cargo run --release -- --screen dashboard --preview night.jpg --night
cargo test --release radar_render_benchmark -- --ignored --nocapture
```

To drive the hardware directly, stop the service with
`systemctl --user stop cooler-lcd`, then run `cargo run --release`.
To deploy local changes, run `cargo install --locked --path .` followed by
`systemctl --user restart cooler-lcd`.

The [panel](src/device.rs) takes whole JPEG frames with a 64-byte header.
The [sender](src/sender.rs) repeats the latest frame every second to keep
the firmware from reverting to its logo. It reconnects after unplugging,
write failures or suspend. The [renderer](src/render.rs) reuses unchanged
frames and re-encodes only the bottom row of JPEG blocks when just the
rotation bar moves.

To add a screen, implement [`Screen`](src/screens/mod.rs) in a new module
under `src/screens/` and register it in `build()` and `NAMES`. Keep slow
work off the frame loop by fetching data on a background thread. Implement
`alerts()` if the screen should interrupt the rotation.

Listed in [Awesome REA](https://awesomerea.org/resources/cooler-lcd-case/).

## License

[MIT](LICENSE)
