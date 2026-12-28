use std::ffi::c_void;
use std::fmt;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr;

use super::{kCFBooleanTrue, CFRelease, CFTypeRef};

type DisplayId = u32;
const OVERRIDES: &str = "/Library/Displays/Contents/Resources/Overrides";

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

struct OwnedCf(CFTypeRef);

impl OwnedCf {
    fn new(value: CFTypeRef, error: &'static str) -> Result<Self, String> {
        if value.is_null() {
            Err(error.into())
        } else {
            Ok(Self(value))
        }
    }
}

impl Drop for OwnedCf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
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
    let mut count = 0;
    let error = unsafe { CGGetOnlineDisplayList(0, ptr::null_mut(), &mut count) };
    if error != 0 {
        return Err(format!(
            "Cannot count online displays (CoreGraphics error {error})"
        ));
    }
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut ids = vec![0; count as usize];
    let error = unsafe { CGGetOnlineDisplayList(count, ids.as_mut_ptr(), &mut count) };
    if error != 0 {
        return Err(format!(
            "Cannot list online displays (CoreGraphics error {error})"
        ));
    }
    ids.truncate(count as usize);
    ids.retain(|&id| unsafe { CGDisplayIsBuiltin(id) == 0 });
    Ok(ids)
}

fn current_mode(id: DisplayId) -> Result<Mode, String> {
    let mode = OwnedCf::new(
        unsafe { CGDisplayCopyDisplayMode(id) },
        "Cannot read current mode",
    )?;
    Ok(unsafe { Mode::read(mode.0) })
}

fn matching_modes(id: DisplayId, logical: Size, pixels: Size) -> Result<Vec<Mode>, String> {
    // Both keys and values are process-lifetime CF constants.
    let options = OwnedCf::new(
        unsafe {
            CFDictionaryCreate(
                ptr::null(),
                &kCGDisplayShowDuplicateLowResolutionModes,
                &kCFBooleanTrue,
                1,
                ptr::null(),
                ptr::null(),
            )
        },
        "Cannot create display-mode options",
    )?;
    let modes = OwnedCf::new(
        unsafe { CGDisplayCopyAllDisplayModes(id, options.0) },
        "Cannot enumerate display modes",
    )?;
    Ok((0..unsafe { CFArrayGetCount(modes.0) })
        .map(|index| unsafe { Mode::read(CFArrayGetValueAtIndex(modes.0, index)) })
        .filter(|mode| mode.usable && mode.logical == logical && mode.pixels == pixels)
        .collect())
}

fn model(id: DisplayId) -> (u32, u32) {
    unsafe { (CGDisplayVendorNumber(id), CGDisplayModelNumber(id)) }
}

fn path_for(vendor: u32, product: u32) -> PathBuf {
    Path::new(OVERRIDES).join(format!(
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

// Install a complete, root-owned file without replacing an existing override.
// The destination and its parents are under the system-wide /Library directory.
const INSTALL_SCRIPT: &str = r#"
set -eu
umask 022
dest=$1
dir=${dest%/*}
/bin/mkdir -p "$dir"
if [ -e "$dest" ] || [ -L "$dest" ]; then
    printf 'Override already exists: %s\n' "$dest" >&2
    exit 1
fi
tmp=$(/usr/bin/mktemp "$dir/.fosxed.XXXXXX")
trap '/bin/rm -f "$tmp"' EXIT
/bin/cat > "$tmp"
/usr/bin/plutil -lint -s "$tmp"
/bin/chmod 0644 "$tmp"
/bin/ln -h "$tmp" "$dest"
"#;

fn install(path: &Path, xml: &str) -> Result<(), String> {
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
    let mut child = Command::new("/usr/bin/sudo")
        .args(["--", "/bin/sh", "-c", INSTALL_SCRIPT, "fosxed-hidpi"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Cannot start the override installer: {e}"))?;
    let written = child.stdin.take().unwrap().write_all(xml.as_bytes());
    let status = child
        .wait()
        .map_err(|e| format!("Cannot wait for the override installer: {e}"))?;
    if !status.success() {
        return Err(format!("Override installation failed ({status})"));
    }
    written.map_err(|e| format!("Cannot send override to the installer: {e}"))
}

pub(super) fn run(args: &[String]) -> Result<(), String> {
    let action = args.first().map_or("status", String::as_str);
    if !matches!(action, "status" | "plan" | "install") {
        return Err("Expected hidpi status, plan, or install".into());
    }
    let mut display = None;
    let mut size = None;
    for pair in args.get(1..).unwrap_or_default().chunks(2) {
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
    let ids = external_displays()?;
    let targets = match display {
        Some(id) if ids.contains(&id) => vec![id],
        Some(id) => return Err(format!("Display {id} is not an online external display")),
        None if action == "status" || ids.len() == 1 => ids,
        None if ids.is_empty() => return Err("No online external display".into()),
        None => {
            return Err(
                "Multiple external displays; run hidpi status and select --display ID".into(),
            )
        }
    };
    if targets.is_empty() {
        println!("No online external display.");
    }
    for id in targets {
        let (vendor, product) = model(id);
        let rotation = unsafe { CGDisplayRotation(id) };
        let current = current_mode(id)?;
        let logical = size.unwrap_or(current.logical);
        let backing = logical.doubled()?;
        println!("Display {id} ({vendor:x}:{product:x}, rotation {rotation}°)");
        println!("  Current: {current}");
        let matches = matching_modes(id, logical, backing)?;
        if matches.is_empty() {
            println!("  HiDPI {logical} -> {backing}: not available");
        } else {
            println!("  Available HiDPI modes at this size:");
            for mode in matches {
                println!("    {mode}");
            }
            if action != "status" {
                println!("No override needed. Select the HiDPI mode in System Settings if listed.");
            }
            continue;
        }
        if action == "status" {
            continue;
        }
        if unsafe { CGDisplayIsInMirrorSet(id) } != 0 || matches!(vendor, 0 | 0x610) || product == 0
        {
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
        if action == "plan" {
            println!("  No changes made.\n\n{xml}");
        } else {
            io::stdout().flush().map_err(|e| e.to_string())?;
            install(&path, &xml)?;
            println!("Installed. Restart, select {logical} HiDPI in System Settings, then run hidpi status to verify.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn rejects_bad_sizes_before_building_profile() {
        for input in ["0x2048", "1152X2048", "1152", "1152x2048x3", "2147483648x1"] {
            assert!(Size::parse(input).is_err(), "accepted {input}");
        }
    }
}
