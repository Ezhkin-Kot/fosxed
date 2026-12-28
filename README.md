# fosxed

**Fix OS X Extended Display.** A small command-line utility for controlling GPU dithering and configuring HiDPI on external macOS displays.

## Build

Requirements: macOS and the Rust toolchain.

```sh
cargo build --release
```

The executable is created at `target/release/fosxed`.

## Commands

```sh
./target/release/fosxed status
./target/release/fosxed disable
./target/release/fosxed enable
./target/release/fosxed watch
```

`watch` checks the display registry every five seconds. It disables dithering only for services whose `external` property is explicitly `true`. Services without that property are left untouched. Rechecking also covers display reconnection and wake-related driver resets.

## HiDPI on an external display

To request 2× rendering **without changing the current UI size**, first preview, then install:

```sh
./target/release/fosxed hidpi plan
./target/release/fosxed hidpi install
```

The commands use the only online external display by default. If more than one is connected, run `fosxed hidpi status` and pass `--display ID`. Use `--size WIDTHxHEIGHT` to request a different logical size, in the display's **current** orientation. For example, `--size 1152x2048` at 90° requests a portrait 2304×4096 HiDPI buffer and writes 4096×2304 to the unrotated panel profile. `plan` is read-only.

`install` uses `sudo` only to create a display override under `/Library/Displays/Contents/Resources/Overrides` on macOS 26 or later. It won't replace an existing override or write to `/System`. The override applies to all displays with the same vendor/product ID. No override is written if CoreGraphics already offers the requested 2× mode. This is separate from `watch` and does not create a virtual display.

After installing, restart and choose the HiDPI resolution in **System Settings → Displays** (enable **Show all resolutions** if needed). Run `fosxed hidpi status --size WIDTHxHEIGHT` to check the active mode's logical and backing sizes and see available refresh rates for the requested HiDPI mode. The override is undocumented; macOS can reject a requested size or offer a different refresh rate. Rendering at 2× and downsampling to the panel is not pixel-perfect if those sizes differ.

To undo, remove **only the override file installed by `fosxed`**, using the exact path printed by `install`, then restart. Do not delete the entire `Overrides` directory.

## Start automatically at login

Keep the executable at a stable path before installing the agent. For example:

```sh
mkdir -p ~/.local/bin
cp target/release/fosxed ~/.local/bin/fosxed
~/.local/bin/fosxed install-agent
```

The LaunchAgent starts `watch` at login and is restarted by launchd if it exits.

To remove automatic startup:

```sh
~/.local/bin/fosxed uninstall-agent
```

The LaunchAgent label is `com.fosxed.agent`. Logs are written to `~/Library/Logs/fosxed.log`.

## Notes

- Only `hidpi install` may request administrator privileges.
- The utility changes the driver property `enableDither` at runtime. This is not a documented, stable macOS preference and may behave differently across macOS releases or display drivers.
- The LaunchAgent reapplies the setting after login and while running; it does not make the driver property permanently persistent across reboot by itself.
- `enable` restores dithering on external displays.
