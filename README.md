# fosxed

**Fix OS X Extended Display.** A small command-line utility for controlling GPU dithering and configuring HiDPI on external macOS displays.

## Build

Requirements: macOS and Rust 1.88 or later. Installing HiDPI overrides requires macOS 26 or later. Dithering control requires a driver exposing the `IOMobileFramebufferAP` service and the `enableDither` property; support is not guaranteed on every Mac.

```sh
cargo build --locked --release
mkdir -p "$HOME/.local/bin"
install -m 755 target/release/fosxed "$HOME/.local/bin/fosxed"
```

If `~/.local/bin` is not on your `PATH`, add `export PATH="$HOME/.local/bin:$PATH"` to your shell startup file (`~/.zshrc` for interactive zsh), then open a new terminal. Verify with `fosxed --version`.

## Commands

```sh
fosxed status
fosxed disable
fosxed enable
fosxed watch
```

`watch` checks the display registry every ten seconds. It disables dithering only for services whose `external` property is explicitly `true`. Services without that property are left untouched. Rechecking also covers display reconnection and wake-related driver resets.

## HiDPI on an external display

To request 2× rendering **without changing the current UI size**, first preview, then install:

```sh
fosxed hidpi plan
fosxed hidpi install
```

The commands use the only online external display by default. If more than one is connected, run `fosxed hidpi status` and pass `--display ID`. Use `--size WIDTHxHEIGHT` to request a different logical size, in the display's **current** orientation. For example, `--size 1152x2048` at 90° requests a portrait 2304×4096 HiDPI buffer and writes 4096×2304 to the unrotated panel profile. `plan` is read-only.

`install` uses `sudo` only to create a display override under `/Library/Displays/Contents/Resources/Overrides` on macOS 26 or later. It won't replace an existing override or write to `/System`. The override applies to all displays with the same vendor/product ID. No override is written if CoreGraphics already offers the requested 2× mode. This is separate from `watch` and does not create a virtual display.

After installing, restart and choose the HiDPI resolution in **System Settings → Displays** (enable **Show all resolutions** if needed). Run `fosxed hidpi status --size WIDTHxHEIGHT` to check the active mode's logical and backing sizes and see available refresh rates for the requested HiDPI mode. The override is undocumented; macOS can reject a requested size, offer a different refresh rate, or change the default scaling because the profile includes the density hint used by the tested configuration. Rendering at 2× and downsampling to the panel is not pixel-perfect if those sizes differ.

To undo, pass the vendor/product pair printed by `hidpi status` or `hidpi plan`, even if the monitor is disconnected:

```sh
fosxed hidpi uninstall --model 4c23:2450
```

Restart to reload display modes. The command removes only a profile marked as managed by `fosxed`. Older profiles did not have this marker. To undo one of those, identify and remove only the exact file originally installed, then restart; never delete the entire `Overrides` directory.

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

The LaunchAgent label is `com.fosxed.agent`. Logs are written to `~/Library/Logs/fosxed.log`.

If you previously installed the `nodither` LaunchAgent, run its `uninstall-agent` command with the old binary first. Existing HiDPI profiles do not need to be reinstalled.

## Release checks

Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, and `cargo build --locked --release`. Tests exercise profile generation and the install/remove helper in a temporary directory, without `sudo`.

Before tagging a stable release, verify on supported hardware: install a new profile, restart, select the exact 2× mode, verify refresh rate, uninstall, and restart again. Check that a pre-existing override is left untouched; also test multiple displays, sleep/reconnect, and LaunchAgent install/uninstall from a graphical login session. Report the tested macOS versions and hardware in the release notes.

## Notes

- Only `hidpi install` and `hidpi uninstall` may request administrator privileges.
- The utility changes the driver property `enableDither` at runtime. This is not a documented, stable macOS preference and may behave differently across macOS releases or display drivers.
- The LaunchAgent reapplies the setting after login and while running; it does not make the driver property permanently persistent across reboot by itself.
- `enable` restores dithering on external displays.
