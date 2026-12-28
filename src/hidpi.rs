use std::ffi::c_void;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;

use crate::platform::{kCFBooleanTrue, CFTypeRef, OwnedCf};

type DisplayId = u32;
const LIBRARY: &str = "/Library";
const OVERRIDE_SUBDIR: &str = "Displays/Contents/Resources/Overrides";
const OVERRIDE_SCRIPT: &str = include_str!("hidpi_override.sh");

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGDisplayShowDuplicateLowResolutionModes: CFTypeRef;
    fn CGGetOnlineDisplayList(max: u32, ids: *mut DisplayId, count: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(id: DisplayId) -> u32;
    fn CGDisplayIsInMirrorSet(id: DisplayId) -> u32;
    fn CGDisplayVendorNumber(id: DisplayId) -> u32;
    fn CGDisplayModelNumber(id: DisplayId) -> u32;
    fn CGDisplayRotation(id: DisplayId) -> f64;
    fn CGDisplayCopyDisplayMode(id: DisplayId) -> CFTypeRef;
    fn CGDisplayCopyAllDisplayModes(id: DisplayId, options: CFTypeRef) -> CFTypeRef;
    fn CGDisplayModeGetWidth(mode: CFTypeRef) -> usize;
    fn CGDisplayModeGetHeight(mode: CFTypeRef) -> usize;
    fn CGDisplayModeGetPixelWidth(mode: CFTypeRef) -> usize;
    fn CGDisplayModeGetPixelHeight(mode: CFTypeRef) -> usize;
    fn CGDisplayModeGetRefreshRate(mode: CFTypeRef) -> f64;
    fn CGDisplayModeIsUsableForDesktopGUI(mode: CFTypeRef) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDictionaryCreate(
        allocator: CFTypeRef,
        keys: *const CFTypeRef,
        values: *const CFTypeRef,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> CFTypeRef;
    fn CFArrayGetCount(array: CFTypeRef) -> isize;
    fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Size(u32, u32);

impl fmt::Display for Size {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}x{}", self.0, self.1)
    }
}

impl Size {
    fn parse(input: &str) -> Result<Self, String> {
        let invalid = || format!("Invalid size {input:?}; expected WIDTHxHEIGHT");
        let (w, h) = input.split_once('x').ok_or_else(invalid)?;
        let size = Self(
            w.parse().map_err(|_| invalid())?,
            h.parse().map_err(|_| invalid())?,
        );
        size.doubled()?;
        Ok(size)
    }

    fn doubled(self) -> Result<Self, String> {
        let double = |n: u32| n.checked_mul(2).filter(|&n| n != 0);
        match (double(self.0), double(self.1)) {
            (Some(w), Some(h)) => Ok(Self(w, h)),
            _ => Err(format!("Cannot double size {self}")),
        }
    }

    fn unrotated(self, degrees: f64) -> Result<Self, String> {
        match degrees.rem_euclid(360.0) {
            0.0 | 180.0 => Ok(self),
            90.0 | 270.0 => Ok(Self(self.1, self.0)),
            _ => Err(format!("Unsupported display rotation: {degrees}")),
        }
    }
}

struct Mode {
    logical: Size,
    pixels: Size,
    hz: f64,
    usable: bool,
}

impl Mode {
    // Caller keeps the mode (or its containing CFArray) alive.
    unsafe fn read(mode: CFTypeRef) -> Self {
        unsafe {
            Self {
                logical: Size(
                    CGDisplayModeGetWidth(mode) as u32,
                    CGDisplayModeGetHeight(mode) as u32,
                ),
                pixels: Size(
                    CGDisplayModeGetPixelWidth(mode) as u32,
                    CGDisplayModeGetPixelHeight(mode) as u32,
                ),
                hz: CGDisplayModeGetRefreshRate(mode),
                usable: CGDisplayModeIsUsableForDesktopGUI(mode),
            }
        }
    }
}

impl fmt::Display for Mode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} logical -> {} pixels", self.logical, self.pixels)?;
        if self.hz > 0.0 {
            write!(f, " @ {} Hz", self.hz)?;
        }
        Ok(())
    }
}

fn external_displays() -> Result<Vec<DisplayId>, String> {
    // A full buffer may have been truncated; retry with room for hot-plugged displays.
    for capacity in [16u32, 32, 64, 128, 256] {
        let mut ids = vec![0; capacity as usize];
        let mut count = 0;
        let error = unsafe { CGGetOnlineDisplayList(capacity, ids.as_mut_ptr(), &mut count) };
        if error != 0 {
            return Err(format!(
                "Cannot list online displays (CoreGraphics error {error})"
            ));
        }
        if count < capacity {
            ids.truncate(count as usize);
            ids.retain(|&id| unsafe { CGDisplayIsBuiltin(id) == 0 });
            return Ok(ids);
        }
    }
    Err("Too many online displays to list reliably".into())
}

fn current_mode(id: DisplayId) -> Result<Mode, String> {
    let mode = unsafe { OwnedCf::from_retained(CGDisplayCopyDisplayMode(id)) }
        .ok_or("Cannot read current mode")?;
    Ok(unsafe { Mode::read(mode.as_ptr()) })
}

fn matching_modes(id: DisplayId, logical: Size, pixels: Size) -> Result<Vec<Mode>, String> {
    // Both keys and values are process-lifetime CF constants.
    let options = unsafe {
        OwnedCf::from_retained(CFDictionaryCreate(
            ptr::null(),
            &kCGDisplayShowDuplicateLowResolutionModes,
            &kCFBooleanTrue,
            1,
            ptr::null(),
            ptr::null(),
        ))
    }
    .ok_or("Cannot create display-mode options")?;
    let modes =
        unsafe { OwnedCf::from_retained(CGDisplayCopyAllDisplayModes(id, options.as_ptr())) }
            .ok_or("Cannot enumerate display modes")?;
    Ok((0..unsafe { CFArrayGetCount(modes.as_ptr()) })
        .map(|index| unsafe { Mode::read(CFArrayGetValueAtIndex(modes.as_ptr(), index)) })
        .filter(|mode| mode.usable && mode.logical == logical && mode.pixels == pixels)
        .collect())
}

fn model(id: DisplayId) -> (u32, u32) {
    unsafe { (CGDisplayVendorNumber(id), CGDisplayModelNumber(id)) }
}

fn path_for(vendor: u32, product: u32) -> PathBuf {
    Path::new(LIBRARY).join(OVERRIDE_SUBDIR).join(format!(
        "DisplayVendorID-{vendor:x}/DisplayProductID-{product:x}"
    ))
}

fn profile(vendor: u32, product: u32, backing: Size) -> String {
    // scale-resolutions: two big-endian u32s followed by a zero byte,
    // matching the HiDPI entry emitted by the reference script.
    let mut bytes = [0u8; 9];
    bytes[..4].copy_from_slice(&backing.0.to_be_bytes());
    bytes[4..8].copy_from_slice(&backing.1.to_be_bytes());
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut data = String::new();
    for &[a, b, c] in bytes.as_chunks::<3>().0 {
        for index in [
            a >> 2,
            ((a & 3) << 4) | (b >> 4),
            ((b & 15) << 2) | (c >> 6),
            c & 63,
        ] {
            data.push(alphabet[index as usize] as char);
        }
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<!-- Managed by fosxed: display override v1 -->
<plist version="1.0">
<dict>
    <key>DisplayVendorID</key><integer>{vendor}</integer>
    <key>DisplayProductID</key><integer>{product}</integer>
    <key>scale-resolutions</key><array><data>{data}</data></array>
    <key>target-default-ppmm</key><real>10.0699301</real>
</dict>
</plist>
"#
    )
}

fn supported_model(vendor: u32, product: u32) -> bool {
    // IOGraphicsTypes.h: unknown vendor ('unkn') and generic product (0x717).
    !matches!(vendor, 0 | 0x610 | 0x756e6b6e) && !matches!(product, 0 | 0x717)
}

fn parse_model(value: &str) -> Result<(u32, u32), String> {
    let invalid = || "Expected hexadecimal VENDOR:PRODUCT, e.g. 4c23:2450".to_string();
    let (vendor, product) = value.split_once(':').ok_or_else(invalid)?;
    let parse = |part: &str| {
        if !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        u32::from_str_radix(part, 16).map_err(|_| invalid())
    };
    let pair = (parse(vendor)?, parse(product)?);
    if !supported_model(pair.0, pair.1) {
        return Err("Cannot manage overrides for Apple or unidentified display models".into());
    }
    Ok(pair)
}

fn check_install_os() -> Result<(), String> {
    let version = Command::new("/usr/bin/sw_vers")
        .arg("-productVersion")
        .output()
        .map_err(|e| format!("Cannot check macOS version: {e}"))?;
    let major = String::from_utf8_lossy(&version.stdout)
        .split('.')
        .next()
        .and_then(|part| part.trim().parse::<u32>().ok());
    if !version.status.success() || !matches!(major, Some(26..)) {
        return Err("Installing HiDPI overrides requires macOS 26 or later".into());
    }
    Ok(())
}

fn override_command(root: &Path, owner: &str, action: &str, vendor: u32, product: u32) -> Command {
    let mut cmd = if root == Path::new(LIBRARY) {
        let mut cmd = Command::new("/usr/bin/sudo");
        cmd.args(["--", "/bin/sh"]);
        cmd
    } else {
        Command::new("/bin/sh")
    };
    cmd.args(["-c", OVERRIDE_SCRIPT, "fosxed-hidpi"])
        .arg(root)
        .args([
            owner,
            action,
            &format!("{vendor:x}"),
            &format!("{product:x}"),
        ]);
    cmd
}

fn manage_override(vendor: u32, product: u32, xml: Option<&str>) -> Result<(), String> {
    let action = if xml.is_some() {
        "install"
    } else {
        "uninstall"
    };
    let mut command = override_command(Path::new(LIBRARY), "0", action, vendor, product);
    let mut child = command
        .stdin(if xml.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()
        .map_err(|e| format!("Cannot start override helper: {e}"))?;
    let written = xml.map_or(Ok(()), |xml| {
        child.stdin.take().unwrap().write_all(xml.as_bytes())
    });
    let status = child
        .wait()
        .map_err(|e| format!("Cannot wait for override helper: {e}"))?;
    if !status.success() {
        return Err(format!("Override {action} failed ({status})"));
    }
    written.map_err(|e| format!("Cannot send profile to override helper: {e}"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Status,
    Plan,
    Install,
}

#[derive(Debug, PartialEq, Eq)]
enum Request {
    Display {
        action: Action,
        display: Option<DisplayId>,
        size: Option<Size>,
    },
    Uninstall {
        vendor: u32,
        product: u32,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HidpiCommand(Request);

pub(crate) fn parse(args: &[String]) -> Result<HidpiCommand, String> {
    if args.first().is_some_and(|a| a == "uninstall") {
        let [_, flag, model] = args else {
            return Err("Usage: fosxed hidpi uninstall --model VENDOR:PRODUCT".into());
        };
        if flag != "--model" {
            return Err("Usage: fosxed hidpi uninstall --model VENDOR:PRODUCT".into());
        }
        let (vendor, product) = parse_model(model)?;
        return Ok(HidpiCommand(Request::Uninstall { vendor, product }));
    }
    let (action, options) = match args.split_first() {
        Some((action, options)) if !action.starts_with("--") => (action.as_str(), options),
        _ => ("status", args),
    };
    let action = match action {
        "status" => Action::Status,
        "plan" => Action::Plan,
        "install" => Action::Install,
        _ => return Err("Expected hidpi status, plan, install, or uninstall".into()),
    };
    let mut display = None;
    let mut size = None;
    for pair in options.chunks(2) {
        match pair {
            [flag, value] if flag == "--display" && display.is_none() => {
                display = Some(
                    value
                        .parse()
                        .map_err(|_| "Invalid CoreGraphics display ID")?,
                );
            }
            [flag, value] if flag == "--size" && size.is_none() => size = Some(Size::parse(value)?),
            _ => return Err("Expected optional --display ID and --size WIDTHxHEIGHT".into()),
        }
    }
    Ok(HidpiCommand(Request::Display {
        action,
        display,
        size,
    }))
}

fn select_displays(
    ids: Vec<DisplayId>,
    action: Action,
    display: Option<DisplayId>,
) -> Result<Vec<DisplayId>, String> {
    match display {
        Some(id) if ids.contains(&id) => Ok(vec![id]),
        Some(id) => Err(format!("Display {id} is not an online external display")),
        None if action == Action::Status || ids.len() == 1 => Ok(ids),
        None if ids.is_empty() => Err("No online external display".into()),
        None => Err("Multiple external displays; run hidpi status and select --display ID".into()),
    }
}

pub(crate) fn run(command: HidpiCommand) -> Result<(), String> {
    match command.0 {
        Request::Display {
            action,
            display,
            size,
        } => run_display(action, display, size),
        Request::Uninstall { vendor, product } => {
            println!(
                "Removing managed profile: {}",
                path_for(vendor, product).display()
            );
            io::stdout().flush().map_err(|e| e.to_string())?;
            manage_override(vendor, product, None)?;
            println!("Removed. Restart to reload display modes.");
            Ok(())
        }
    }
}

fn run_display(
    action: Action,
    display: Option<DisplayId>,
    size: Option<Size>,
) -> Result<(), String> {
    let targets = select_displays(external_displays()?, action, display)?;
    if targets.is_empty() {
        println!("No online external display.");
    }
    let mut partial_status = false;
    for id in targets {
        let (vendor, product) = model(id);
        let rotation = unsafe { CGDisplayRotation(id) };
        println!("Display {id} ({vendor:x}:{product:x}, rotation {rotation}°)");
        let query = || {
            let current = current_mode(id)?;
            println!("  Current: {current}");
            let logical = size.unwrap_or(current.logical);
            let backing = logical.doubled()?;
            matching_modes(id, logical, backing).map(|modes| (logical, backing, modes))
        };
        let (logical, backing, matches) = match query() {
            Ok(result) => result,
            Err(error) if action == Action::Status && display.is_none() => {
                eprintln!("Display {id}: {error}");
                partial_status = true;
                continue;
            }
            Err(error) => return Err(error),
        };
        if matches.is_empty() {
            println!("  HiDPI {logical} -> {backing}: not available");
        } else {
            println!("  Available HiDPI modes at this size:");
            for mode in matches {
                println!("    {mode}");
            }
            if action != Action::Status {
                println!("No override needed. Select the HiDPI mode in System Settings if listed.");
            }
            continue;
        }
        if action == Action::Status {
            continue;
        }
        if unsafe { CGDisplayIsInMirrorSet(id) } != 0 || !supported_model(vendor, product) {
            return Err(
                "Cannot prepare overrides for mirrored, Apple, or unidentified displays".into(),
            );
        }
        let native_backing = backing.unrotated(rotation)?;
        let path = path_for(vendor, product);
        if path.symlink_metadata().is_ok() {
            return Err(format!(
                "Will not replace the existing override: {}",
                path.display()
            ));
        }
        let xml = profile(vendor, product, native_backing);
        println!("  Unrotated HiDPI buffer: {native_backing}");
        println!("  Override path: {}", path.display());
        println!("  Applies to every display with this vendor/product ID.");
        if action == Action::Plan {
            println!("  No changes made.\n\n{xml}");
        } else {
            io::stdout().flush().map_err(|e| e.to_string())?;
            check_install_os()?;
            let online = external_displays()?;
            if !online.contains(&id)
                || (display.is_none() && online.len() != 1)
                || model(id) != (vendor, product)
                || unsafe { CGDisplayIsInMirrorSet(id) != 0 || CGDisplayRotation(id) != rotation }
                || (size.is_none() && current_mode(id)?.logical != logical)
            {
                return Err("Display configuration changed; run hidpi plan again".into());
            }
            manage_override(vendor, product, Some(&xml))?;
            println!("Installed. Restart, select {logical} HiDPI in System Settings, then run hidpi status to verify.");
        }
    }
    if partial_status {
        Err("Cannot read all external displays".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_requests_without_accessing_displays() {
        let parse_args =
            |args: &[&str]| parse(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(
            parse_args(&["--display", "2"]).unwrap().0,
            Request::Display {
                action: Action::Status,
                display: Some(2),
                size: None,
            }
        );
        assert_eq!(
            parse_args(&["install", "--size", "1152x2048"]).unwrap().0,
            Request::Display {
                action: Action::Install,
                display: None,
                size: Some(Size(1152, 2048)),
            }
        );
        assert_eq!(
            parse_args(&["uninstall", "--model", "4c23:2450"])
                .unwrap()
                .0,
            Request::Uninstall {
                vendor: 0x4c23,
                product: 0x2450
            }
        );
        assert!(parse_args(&["plan", "--display"]).is_err());
        assert!(parse_args(&["plan", "--display", "2", "--display", "3"]).is_err());
        assert!(parse_args(&["uninstall", "--display", "2"]).is_err());
    }

    #[test]
    fn requires_an_explicit_target_for_multiple_displays() {
        assert_eq!(
            select_displays(vec![2, 3], Action::Status, None).unwrap(),
            vec![2, 3]
        );
        assert!(select_displays(vec![2, 3], Action::Install, None).is_err());
        assert_eq!(
            select_displays(vec![2, 3], Action::Install, Some(3)).unwrap(),
            vec![3]
        );
        assert!(select_displays(vec![2], Action::Plan, Some(3)).is_err());
        assert!(select_displays(vec![], Action::Plan, None).is_err());
    }

    #[test]
    fn portrait_plan_uses_unrotated_backing_size() {
        let backing = Size::parse("1152x2048").unwrap().doubled().unwrap();
        assert_eq!(backing, Size(2304, 4096));
        for rotation in [90.0, 270.0, -90.0] {
            assert_eq!(backing.unrotated(rotation).unwrap(), Size(4096, 2304));
        }
        for rotation in [0.0, 180.0] {
            assert_eq!(backing.unrotated(rotation).unwrap(), backing);
        }
        assert!(backing.unrotated(45.0).is_err());
    }

    #[test]
    fn profile_matches_reference_encoding() {
        let xml = profile(0x4c23, 0x2450, Size(4096, 2304));
        assert!(xml.contains("<key>DisplayVendorID</key><integer>19491</integer>"));
        assert!(xml.contains("<key>DisplayProductID</key><integer>9296</integer>"));
        assert!(xml.contains("<data>AAAQAAAACQAA</data>"));
        assert!(path_for(0x23, 0x50).ends_with("DisplayVendorID-23/DisplayProductID-50"));
    }

    #[test]
    fn rejects_generic_and_malformed_model_ids() {
        assert_eq!(parse_model("4C23:2450").unwrap(), (0x4c23, 0x2450));
        for value in [
            "756e6b6e:2450",
            "4c23:717",
            "610:2450",
            "0:0",
            "1:../2",
            "+1:2",
        ] {
            assert!(parse_model(value).is_err(), "accepted {value}");
        }
    }

    #[test]
    fn override_helper_preserves_unmanaged_paths() {
        use std::fs;
        use std::os::unix::fs::{symlink, PermissionsExt};

        struct Temp(PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let temp = Command::new("/usr/bin/mktemp")
            .args(["-d", "/tmp/fosxed-test.XXXXXX"])
            .output()
            .unwrap();
        assert!(temp.status.success());
        let temp = Temp(PathBuf::from(
            String::from_utf8(temp.stdout).unwrap().trim(),
        ));
        let root = &temp.0;
        let owner = crate::platform::uid().to_string();
        let run = |action, data: &str| {
            let mut child = override_command(root, &owner, action, 0x4c23, 0x2450)
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let _ = child.stdin.take().unwrap().write_all(data.as_bytes());
            child.wait_with_output().unwrap()
        };
        let xml = profile(0x4c23, 0x2450, Size(4096, 2304));
        let vendors = root.join(OVERRIDE_SUBDIR);
        let vendor = vendors.join("DisplayVendorID-4c23");
        let dest = vendor.join("DisplayProductID-2450");
        assert!(!run("install", "invalid").status.success());
        assert!(!dest.exists());
        let result = run("install", &xml);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(fs::read_to_string(&dest).unwrap(), xml);
        assert!(!run("install", "replacement").status.success());
        assert!(run("uninstall", "").status.success());
        assert!(!dest.exists());

        fs::write(&dest, "foreign").unwrap();
        assert!(!run("uninstall", "").status.success());
        assert_eq!(fs::read_to_string(&dest).unwrap(), "foreign");
        fs::remove_file(&dest).unwrap();
        fs::create_dir(&dest).unwrap();
        assert!(!run("install", &xml).status.success());
        assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
        fs::remove_dir(&dest).unwrap();

        fs::set_permissions(&vendor, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(!run("install", &xml).status.success());
        fs::remove_dir(&vendor).unwrap();
        let other = root.join("other");
        fs::create_dir(&other).unwrap();
        symlink(&other, &vendor).unwrap();
        assert!(!run("install", &xml).status.success());
        assert_eq!(fs::read_dir(other).unwrap().count(), 0);
    }

    #[test]
    fn rejects_bad_sizes_before_building_profile() {
        for input in ["0x2048", "1152X2048", "1152", "1152x2048x3", "2147483648x1"] {
            assert!(Size::parse(input).is_err(), "accepted {input}");
        }
    }
}
