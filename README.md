<h1 align="center">cooler-lcd</h1>

<p align="center">
  Live screens for the LCD on Thermalright Vision CPU coolers,<br>
  drawn in the colors and font of your Omarchy theme.
</p>

<p align="center">
  <img src="docs/rig.jpg" width="280" alt="The dashboard on a Thermalright Phantom Spirit 120 Vision's screen, inside a white case above a GeForce RTX card">
</p>

A tiny driver for the 480x480 screen on Thermalright Vision coolers (USB
`87ad:70db`, e.g. Phantom Spirit 120 Vision), and a lightweight replacement
for TRCC. It cycles through screens, follows theme switches live, and takes
commands from scripts and keybindings.

## Screens

<table>
  <tr>
    <td valign="top" width="50%">
      <p align="center">
        <img src="docs/dashboard.jpg" width="360" alt="The dashboard: clock, CPU and GPU ring gauges, and a ten-minute temperature chart">
      </p>
      <b><code>dashboard</code></b>: the clock and date, a ring gauge each for
      the CPU and GPU (temperature outside, load inside), memory, GPU power,
      and the last ten minutes of temperatures as a chart.
    </td>
    <td valign="top" width="50%">
      <p align="center">
        <img src="docs/usage.jpg" width="360" alt="The usage screen: Claude Code's session at 64%, then weekly limits and other agents">
      </p>
      <b><code>usage</code></b>: Claude Code, Codex and other agents' plan
      usage, in type big enough to read from your chair: the most used
      agent's plan and headline limit as a huge percentage over a bar with a
      pace marker, and the time until it resets, then one line each for the
      rest, most used first, with a count of any free resets (Codex's).
    </td>
  </tr>
</table>

**`radar`**: a surveillance radar scope over Reykjavik and Keflavik with live
air traffic: a rotating sweep, range rings, the coastline, runways and their
extended centerlines, arrivals and departures with their runway
(`ARR ICE614 BIKF 19`), and each aircraft with its history trail, velocity
vector and data block (callsign, altitude in hundreds of feet,
climb/descent, ground speed). The map can be turned to face the way the
panel does, so traffic on the screen's right is off to your right.

**`music`**: what's playing in Spotify, a browser, VLC or mpv (with
`mpv-mpris`): the album art across the whole screen, the title and artist
over its shaded bottom, and how far through the track it is in the bar
along the bottom edge (even with `rotate_bar = false`). It's in the
rotation only while something plays, and for half a minute after it
pauses.

With more than one screen on, a thin bar along the bottom edge counts down
to the next. A screen with news (a hot CPU, a nearly spent limit, an
emergency squawk) takes over the panel, and while the desktop is locked a
dim clock stands in for them all. At night the panel dims, so it doesn't
glow across a dark room.

**Lightweight:** ~0.5% of one core for the still screens, ~2.5% while the
animated radar is up, and ~35 MB of memory (most of that is NVIDIA's NVML
library, loaded for the GPU readings).

## Install

```sh
cargo install --path .
sudo cp dist/70-cooler-lcd.rules /etc/udev/rules.d/ && sudo udevadm control --reload && sudo udevadm trigger
cp dist/cooler-lcd.service ~/.config/systemd/user/
systemctl --user enable --now cooler-lcd
```

The udev rule gives the logged-in user access to the screen and keeps USB
autosuspend off for it.

If TRCC is installed, keep it from grabbing the screen on login: remove any
`trcc` line from `~/.config/hypr/autostart.lua`, and add `Hidden=true` to
`~/.config/autostart/trcc.desktop`.

### Day to day

```sh
journalctl --user -u cooler-lcd                              # logs
cargo install --path . && systemctl --user restart cooler-lcd # deploy changes
systemctl --user stop cooler-lcd                             # hand the screen back to TRCC
```

## Control

The running service takes commands over a socket at
`$XDG_RUNTIME_DIR/cooler-lcd.sock`, readable only by you; without
`XDG_RUNTIME_DIR` there's no socket (`src/control.rs`):

```sh
cooler-lcd next                        # show the next screen
cooler-lcd show radar                  # jump to a configured screen
cooler-lcd on radar                    # put a screen in the rotation and show it
cooler-lcd off radar                   # take it out again
cooler-lcd toggle radar                # one or the other; prints which
cooler-lcd flash "Build finished"      # show a message for one rotation
cooler-lcd image chart.png --for 30s   # fill the panel with an image for 30 seconds
cooler-lcd image status.png --until-next --wait # hold it and wait for delivery
cooler-lcd snapshot panel.jpg          # save what the panel shows as a JPEG
cooler-lcd timer 25m                   # count down on the panel (1h30m, 90s, 25)
cooler-lcd timer stop                  # cancel it
cooler-lcd night on                    # dim the panel now (off: keep it bright)
cooler-lcd night auto                  # back to the schedule; `night` says how it is
```

A screen that's off is skipped by the rotation and never takes over the
panel (the radar doesn't fetch traffic either), but `show` still brings it
up for one turn. It starts off again when the service restarts if the
config lists it under `off`.

<p align="center">
  <img src="docs/timer.jpg" width="280" alt="A timer: a ring two thirds of the way round, 1:14 left in the middle, until 00:26 under it">
</p>

A timer holds the panel while it runs: a huge ring running down around the
minutes and seconds left. The rotation and takeovers wait, and `next` and
`show` are refused, though pushed messages and images still show over it.
When time's up it counts the time since until `cooler-lcd next` (or
`timer stop`) dismisses it. It runs on the wall clock, so time spent
suspended counts.

At night, from 22:00 to 07:00 unless the config says otherwise, every
screen is drawn darker: backgrounds sink nearly to black, and text, art and
gauges keep about a third of their light, still readable from your chair.
`night on` and `night off` hold until the schedule next changes (so a panel
kept bright one evening dims again the next), or `night auto`. `snapshot`
saves the last frame successfully sent on the current USB connection,
including any dimming. It fails if no frame has made it through yet or
the service has detected a disconnect. Snapshot paths must be UTF-8,
with no line breaks or trailing whitespace. If another snapshot is still
writing, the service asks you to try again.

While the desktop is away, timed messages, images and running timers
still show over the dim clock. Expired timers and content held with
`--until-next` wait behind the clock until you're back. You can still
use `next` to dismiss pushed content or an expired timer. The service
refuses screen switches with `next` or `show` until you're back.

### Push content from scripts

```sh
cooler-lcd image "reports/build chart.png" --for 30s
cooler-lcd flash "Build passed" --color '#22c55e' --icon '+' --for 10s
cooler-lcd flash "Deployment needs attention" --until-next --wait
cooler-lcd next                        # dismiss pushed content
cooler-lcd flash -- "--literal text"  # text beginning with an option
```

Messages and images show for one rotation by default. `--for` accepts the
same lengths as timers (`30s`, `2m`, `1h30m`, or bare minutes), from one
second through 24 hours. `--until-next` holds content until `next`, a new
submission, or another command that replaces it. `--for` and
`--until-next` cannot be combined.

`--wait` blocks until the first frame has been successfully sent over USB.
Without it, success means the service accepted the content. Its display
time starts with that first send, so an image submitted while unplugged
still gets its full turn after reconnection. A waiting command fails if
its content is replaced or dismissed before it is shown. If a write is
already in progress, its result decides whether the command succeeds.
New submissions replace older ones without queuing.

Images are centered, scaled to cover 480×480 and cropped, with EXIF
orientation applied and transparency on black. JPEG, PNG, WebP, GIF, BMP,
ICO and TIFF are supported; animated files show their first frame. Input
must be a local regular file, at most 10 MiB and 4096 pixels per side.
Decoding and resizing run outside the frame loop. Once accepted, the
source file can be removed.

For messages, `--color '#rrggbb'` sets the accent bar and icon color.
`--icon TEXT` puts 1–4 printable characters above the message using the
current theme font; choose a symbol that font contains. These options
apply only to `flash`. Messages are limited to 1024 bytes.

Pushed content covers the carousel, away clock or timer. Dismissing it
reveals what it covered; a timer keeps counting while covered. `next`
dismisses the content first and leaves a running timer intact. When a
covered timer runs out, the content comes down so you see time's up.
Alerts that come up meanwhile take over once the content is gone, and
`on NAME` queues its screen behind the content rather than replacing it.

## Config

Optional, at `~/.config/cooler-lcd/config.toml` (see `dist/config.toml`):

```toml
screens = ["dashboard", "usage", "radar", "music"]   # shown in order
off = ["radar"]           # configured, but out of the rotation until `cooler-lcd on`
rotate_seconds = 15       # time per screen when more than one is listed
rotate_bar = true         # the bar counting down to the next screen

[radar]
heading = 0               # compass bearing at the top of the scope (0 = north up)
center = [64.05, -22.25]  # [latitude, longitude] at the middle of the scope

[night]
schedule = "22:00-07:00"  # when the panel dims: hours, "sunset" or "never"
brightness = 0.6          # what the brightest colors keep at night, 0.2 to 1
```

For `heading`, use the direction you face when you look at the panel. The
bezel's labels stay true compass bearings and an N marks north. `center`
can be your home: the config file stays on your machine, and adsb.fi is
only asked about a spot rounded to 0.1 degrees.

With `schedule = "sunset"` it's dim from sunset to sunrise at the radar's
`center`, whether or not the radar is on; set that to where you are. Far
north that's most of a winter's day, so hours are the default.

Restart the service after editing it. A broken config is logged and the
defaults are used.

## How it works

- **Screen:** a 480x480 panel that only accepts whole pictures. Each frame is a
  64-byte header + JPEG sent over USB bulk (`src/device.rs`). The firmware
  falls back to the Thermalright logo after ~2-3 s without a frame, so the last
  frame is resent every second.
- **Screens:** each screen in `src/screens/` gathers its own data and draws
  itself with the helpers in `src/draw.rs`. A frame is redrawn and re-encoded
  only when the screen reports a change, the theme changes, or the next screen
  rotates in (`src/render.rs`). Still screens run at one frame a second;
  animated ones set their own `interval()`.
- **Rotation bar:** with more than one screen on, a thin bar along the
  bottom edge fills up as the next screen draws near, at 30 fps. Frames are
  encoded with a JPEG restart marker after every row of blocks, so moving
  the bar re-encodes only the bottom row and splices it into the last
  frame: about 0.1% of a core.
- **Takeovers:** while the carousel is showing, every screen is asked about
  once a second what needs attention, even while it's hidden. When something
  starts, its screen jumps the queue and stays up for a full rotation, and
  screens with news at the same time take turns: the dashboard when the CPU
  or GPU reaches 85° (it must cool below 75° to trigger again), usage when a
  plan limit passes 90%, and the radar on an emergency squawk or an
  Icelandair flight on approach. A condition that lasts doesn't pin its
  screen. It can take over again after ten minutes unseen, including
  time asleep. This keeps a reading that flickers at a threshold from
  repeatedly taking over. Queued alerts that clear before their turn
  are skipped. The radar only sees traffic while it has been on screen
  recently, since it doesn't fetch just to check.
- **Sensors:** CPU temperature from hwmon (`k10temp` Tdie/Tctl,
  `coretemp`), CPU load and memory from `/proc`, GPU temperature, load and
  power from NVML, polled every 3 s. Missing sensors are retried every 30 s
  (`src/screens/sensors.rs`). If a poll stalls for 15 s or the machine
  sleeps that long, readings stay blank until a fresh sample arrives.
- **Theme:** colors from `~/.local/state/omarchy/current/theme/colors.toml`,
  font from `omarchy-font-current` via fontconfig, falling back to the system
  sans (`src/theme.rs`). Both are reloaded when `colors.toml` or
  `~/.config/fontconfig/fonts.conf` changes.
- **Plan usage:** read from the records Omarchy's Agents bar widget
  (`omarchy.agents`) writes to `~/.local/state/omarchy/agents/usage/`, one
  JSON file per agent, re-read whenever one changes. No network and no
  credentials of its own; the numbers are as fresh as the bar's (every 15
  minutes by default, `omarchy bar set omarchy.agents refreshIntervalSec 300
  --json` for 5). The big bar's notch marks where an even spend across the
  window would be by now. Limits older than 45 minutes, or that the last
  refresh couldn't update, are dimmed, and for the agent on top their age
  replaces the time until the reset (`src/screens/usage/`).
- **Radar:** aircraft from [adsb.fi](https://adsb.fi)'s open data API
  (community ADS-B receivers, no key, personal non-commercial use), polled
  every 10 s while the radar is on screen and for 20 s after it rotates
  out. Turning the radar off, going away or losing the panel cancels that
  grace period. Polling backs off on errors and slows down on HTTP 429.
  ([adsb.lol](https://adsb.lol) serves the same format but kept rate
  limiting it.) Positions are dead reckoned between polls, so blips glide
  at the 15 fps animation rate. The static scope, rings and map are drawn
  once per theme. Text layouts and glyph coverage are cached with bounded
  memory. Moving labels use eight subpixel phases per axis (at most 1/16
  pixel rounding). Coastline from Natural Earth, runways from OurAirports
  (`src/screens/radar/`).
- **Music:** players are found on the session bus over MPRIS, polled
  with `busctl` (one call for the list of players, one for each player's
  state) every 2 s while the screen is up and every 5 s while it isn't,
  about 0.1% of a core. Polling pauses while music is switched off, the
  desktop is away, or the panel is disconnected. A playing player wins,
  then a paused one. Turning music on wakes discovery in the background;
  it joins the rotation once a player is found. The track's position is run
  on between polls, so the bar keeps moving. Album art is read from wherever
  the player points (a regular file, an inline `data:`
  URL, or the web, capped at 10 MB and 2048 pixels a side), then scaled
  and shaded on a separate worker only while music is visible, so slow art
  never delays playback updates. The cache follows the player, track and
  local file revision, including players that reuse a cover path
  (`src/screens/music/`).
- **Away:** while the Hyprland session is locked or every monitor is off,
  a dim clock replaces the screens, which stop updating, so the radar stops
  fetching and plan usage isn't on display. The clock also covers startup
  until Hyprland answers or is absent. Checked every 2 s over
  Hyprland's IPC socket (`src/desktop.rs`).
- **Night:** the picture is passed through a tone curve on its way to the
  encoder: each channel scaled to `brightness` at its brightest and darker
  values down by more (`out = brightness * in^1.2`), so the background,
  where most of the glow comes from, sinks further than the text on it.
  Applying it to the finished picture covers everything a screen draws:
  album art and the radar's fixed colors as well as the theme's. The away
  clock is left alone, being dim already. A light theme (`mode = "light"`
  in its `colors.toml`) would still glow, as a gray field, so at night it
  turns dark in its own hues first: the background, text and their
  in-betweens have their lightness flipped, and accents take the lighter
  of theirs and its flip (`src/theme.rs`). For `"sunset"`, the sun's
  elevation is worked out every frame from NOAA's formulas
  (`src/night.rs`, `src/sun.rs`).
- **Recovery:** a sender thread owns the panel and resends the latest frame
  every second whatever the frame loop is doing (`src/sender.rs`). It
  reconnects when the cooler is unplugged or a write fails, and after
  suspend (detected when boot time advances over 5 s more than the
  monotonic clock). Reconnection waits for a fresh frame of the current
  content.

## Development

```sh
cargo run --release                                          # drive the screen
cargo run --release -- --preview out.jpg                     # render one frame to a file
cargo run --release -- --screen dashboard --preview out.jpg  # preview a specific screen
cargo run --release -- --preview out.jpg --night             # ... as it looks at night
cargo test                                                   # unit tests
cargo test --release radar_render_benchmark -- --ignored --nocapture # render timings
```

Only one program can use the screen at a time, so stop the service (or TRCC,
with `trcc kill`) first. A preview starts from scratch, so the dashboard's
load and chart are empty; `cooler-lcd snapshot` saves what the running
service shows instead.

### Adding a screen

Implement the `Screen` trait in a new module under `src/screens/` and register
it in `build()` and `NAMES` in `src/screens/mod.rs`. `update()` runs inside the
frame loop, so fetch anything slow (network, big files) on a background thread.
Implement `alerts()` to take over the panel when something happens.

Listed in [Awesome REA](https://awesomerea.org/resources/cooler-lcd-case/).

## License

MIT, see [LICENSE](LICENSE).
