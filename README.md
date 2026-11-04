# nodither

A small command-line utility for controlling GPU dithering on external displays on macOS.

## Build

Requirements: macOS and the Rust toolchain.

```sh
cargo build --release
```

The executable is created at `target/release/nodither`.

## Commands

```sh
./target/release/nodither status
./target/release/nodither disable
./target/release/nodither enable
./target/release/nodither watch
```

`watch` checks the display registry every five seconds. It disables dithering only for services whose `external` property is explicitly `true`. Services without that property are left untouched. Rechecking also covers display reconnection and wake-related driver resets.

## Start automatically at login

Keep the executable at a stable path before installing the agent. For example:

```sh
mkdir -p ~/.local/bin
cp target/release/nodither ~/.local/bin/nodither
~/.local/bin/nodither install-agent
```

The LaunchAgent starts `watch` at login and is restarted by launchd if it exits.

To remove automatic startup:

```sh
~/.local/bin/nodither uninstall-agent
```

Logs are written to `~/Library/Logs/nodither.log`.

## Notes

- No administrator privileges are requested by the utility.
- The utility changes the driver property `enableDither` at runtime. This is not a documented, stable macOS preference and may behave differently across macOS releases or display drivers.
- The LaunchAgent reapplies the setting after login and while running; it does not make the driver property permanently persistent across reboot by itself.
- `enable` restores dithering on external displays.
