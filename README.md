# fosxed (Fix OS X External Display)

A small command-line utility for controlling GPU dithering and configuring HiDPI
on external macOS displays.

## Install from GitHub Releases

The prebuilt binary is for **Apple Silicon** Macs. Download `v0.0.1` and install
it in `~/.local/bin` without `sudo`. On Intel, use the source build below.

```sh
(
  tmp=$(mktemp -d "${TMPDIR:-/tmp}/fosxed.XXXXXX")
  trap 'rm -rf -- "$tmp"' EXIT
  curl -fL 'https://github.com/Ezhkin-Kot/fosxed/releases/download/v0.3.0/fosxed-macos-arm64' -o "$tmp/fosxed"
  mkdir -p "$HOME/.local/bin"
  install -m 755 "$tmp/fosxed" "$HOME/.local/bin/fosxed"
)
```

## Build from source

Requirements: macOS and Rust 1.88 or later. Installing HiDPI overrides requires
macOS 26 or later. Dithering control requires a driver exposing the
`IOMobileFramebufferAP` service and the `enableDither` property; support is not
guaranteed on every Mac.

```sh
cargo build --locked --release
mkdir -p "$HOME/.local/bin"
install -m 755 target/release/fosxed "$HOME/.local/bin/fosxed"
```

If `~/.local/bin` is not on your `PATH`, add
`export PATH="$HOME/.local/bin:$PATH"` to your shell startup file (`~/.zshrc`
for interactive zsh), then open a new terminal. Verify with `fosxed --version`.

## Commands

```sh
fosxed status
fosxed disable
fosxed enable
fosxed watch
```

`watch` checks the display registry every ten seconds. It disables dithering
only for services whose `external` property is explicitly `true`. Services
without that property are left untouched. Rechecking also covers display
reconnection and wake-related driver resets.

## HiDPI on an external display

To request 2x rendering **without changing the current UI size**, first preview,
then install:

```sh
fosxed hidpi plan
fosxed hidpi install
```

The commands use the only online external display by default. If more than one
is connected, run `fosxed hidpi status` and pass `--display ID`. Use
`--size WIDTHxHEIGHT` to request a different logical size, in the display's
**current** orientation. For example, `--size 1152x2048` at 90 degrees requests
a portrait 2304x4096 HiDPI buffer and writes 4096x2304 to the unrotated panel
profile. `plan` is read-only.

`install` uses `sudo` only to create a display override under
`/Library/Displays/Contents/Resources/Overrides` on macOS 26 or later. It won't
replace an existing override or write to `/System`. The override applies to all
displays with the same vendor/product ID. No override is written if CoreGraphics
already offers the requested 2x mode. This is separate from `watch` and does not
create a virtual display.

After installing, restart and choose the HiDPI resolution in **System Settings
-> Displays** (enable **Show all resolutions** if needed). Run
`fosxed hidpi status --size WIDTHxHEIGHT` to check the active mode's logical and
backing sizes and see available refresh rates for the requested HiDPI mode. The
override is undocumented; macOS can reject a requested size, offer a different
refresh rate, or change the default scaling because the profile includes the
density hint used by the tested configuration. Rendering at 2x and downsampling
to the panel is not pixel-perfect if those sizes differ.

To undo, pass the vendor/product pair printed by `hidpi status` or `hidpi plan`,
even if the monitor is disconnected:

```sh
fosxed hidpi uninstall --model 4c23:2450
```

Restart to reload display modes. The command removes only a profile marked as
managed by `fosxed`. Older profiles did not have this marker. To undo one of
those, identify and remove only the exact file originally installed, then
restart; never delete the entire `Overrides` directory.

## Start automatically at login

Install the executable in `~/.local/bin` as above before enabling the agent:

```sh
fosxed install-agent
```

The LaunchAgent starts `watch` at login and is restarted by launchd if it exits.

To remove automatic startup:

```sh
fosxed uninstall-agent
```

The LaunchAgent label is `com.fosxed.agent`. Logs are written to
`~/Library/Logs/fosxed.log`.

## Notes

- Only `hidpi install` and `hidpi uninstall` may request administrator
  privileges.
- The utility changes the driver property `enableDither` at runtime. This is not
  a documented, stable macOS preference and may behave differently across macOS
  releases or display drivers.
- The LaunchAgent reapplies the setting after login and while running; it does
  not make the driver property permanently persistent across reboot by itself.
- `enable` restores dithering on external displays.
