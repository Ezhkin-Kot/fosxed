mod hidpi;

use std::env;
use std::ffi::{c_char, c_void, CString};
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::Duration;

type KernReturn = i32;
type IoObject = u32;
type IoService = IoObject;
type IoIterator = IoObject;
type CFTypeRef = *const c_void;
type CFStringRef = *const c_void;
type CFDictionaryRef = *const c_void;
type CFMutableDictionaryRef = *mut c_void;
type CFAllocatorRef = *const c_void;
type CFBooleanRef = *const c_void;

const KERN_SUCCESS: KernReturn = 0;
const K_IO_SERVICE_PLANE: &[u8] = b"IOService\0";
const K_CF_STRING_ENCODING_UTF8: u32 = 0x08000100;
const K_IO_REGISTRY_OPTION_NONE: u32 = 0;
const K_IO_REGISTRY_RECURSIVE: u32 = 1;
const K_IO_REGISTRY_INCLUDE_PARENT: u32 = 2;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFMutableDictionaryRef;
    fn IOServiceGetMatchingServices(
        port: u32,
        matching: CFDictionaryRef,
        iterator: *mut IoIterator,
    ) -> KernReturn;
    fn IOIteratorNext(iterator: IoIterator) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> KernReturn;
    fn IORegistryEntrySearchCFProperty(
        entry: IoObject,
        plane: *const c_char,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
    fn IORegistryEntrySetCFProperty(
        entry: IoObject,
        key: CFStringRef,
        value: CFTypeRef,
    ) -> KernReturn;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFAllocatorDefault: CFAllocatorRef;
    static kCFBooleanTrue: CFBooleanRef;
    static kCFBooleanFalse: CFBooleanRef;
    fn CFStringCreateWithCString(
        alloc: CFAllocatorRef,
        c_str: *const c_char,
        encoding: u32,
    ) -> CFStringRef;
    fn CFBooleanGetValue(value: CFBooleanRef) -> bool;
    fn CFRelease(value: CFTypeRef);
}

#[derive(Clone, Debug, PartialEq)]
struct DisplayState {
    index: usize,
    external: Option<bool>,
    dither: Option<bool>,
}

fn cf_key(value: &str) -> CFStringRef {
    let c = CString::new(value).unwrap();
    unsafe { CFStringCreateWithCString(kCFAllocatorDefault, c.as_ptr(), K_CF_STRING_ENCODING_UTF8) }
}

fn read_bool(service: IoService, key: &str) -> Option<bool> {
    let key_ref = cf_key(key);
    if key_ref.is_null() {
        return None;
    }
    let value = unsafe {
        IORegistryEntrySearchCFProperty(
            service,
            K_IO_SERVICE_PLANE.as_ptr() as *const c_char,
            key_ref,
            kCFAllocatorDefault,
            K_IO_REGISTRY_OPTION_NONE | K_IO_REGISTRY_RECURSIVE | K_IO_REGISTRY_INCLUDE_PARENT,
        )
    };
    unsafe {
        CFRelease(key_ref);
    }
    if value.is_null() {
        return None;
    }
    let result = unsafe { CFBooleanGetValue(value as CFBooleanRef) };
    unsafe {
        CFRelease(value);
    }
    Some(result)
}

fn set_dither(service: IoService, enabled: bool) -> KernReturn {
    let key = cf_key("enableDither");
    let value = unsafe {
        if enabled {
            kCFBooleanTrue
        } else {
            kCFBooleanFalse
        }
    };
    let result = unsafe { IORegistryEntrySetCFProperty(service, key, value) };
    unsafe {
        CFRelease(key);
    }
    result
}

fn scan() -> Vec<DisplayState> {
    let class = CString::new("IOMobileFramebufferAP").unwrap();
    let matching = unsafe { IOServiceMatching(class.as_ptr()) };
    if matching.is_null() {
        return Vec::new();
    }

    let mut iterator: IoIterator = 0;
    let kr = unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) };
    if kr != KERN_SUCCESS || iterator == 0 {
        return Vec::new();
    }

    let mut result = Vec::new();
    let mut index = 0;
    loop {
        let service = unsafe { IOIteratorNext(iterator) };
        if service == 0 {
            break;
        }
        index += 1;
        result.push(DisplayState {
            index,
            external: read_bool(service, "external"),
            dither: read_bool(service, "enableDither"),
        });
        unsafe {
            IOObjectRelease(service);
        }
    }
    unsafe {
        IOObjectRelease(iterator);
    }
    result
}

fn with_services(mut action: impl FnMut(usize, Option<bool>, IoService)) -> usize {
    let class = CString::new("IOMobileFramebufferAP").unwrap();
    let matching = unsafe { IOServiceMatching(class.as_ptr()) };
    if matching.is_null() {
        return 0;
    }
    let mut iterator: IoIterator = 0;
    if unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) } != KERN_SUCCESS
        || iterator == 0
    {
        return 0;
    }
    let mut index = 0;
    loop {
        let service = unsafe { IOIteratorNext(iterator) };
        if service == 0 {
            break;
        }
        index += 1;
        let external = read_bool(service, "external");
        action(index, external, service);
        unsafe {
            IOObjectRelease(service);
        }
    }
    unsafe {
        IOObjectRelease(iterator);
    }
    index
}

fn print_status() {
    println!("fosxed");
    println!("Display services:");
    let states = scan();
    if states.is_empty() {
        println!("  No IOMobileFramebufferAP services found.");
        return;
    }
    for s in states {
        println!("\nService #{}", s.index);
        match s.external {
            Some(true) => println!("  Display type: EXTERNAL"),
            Some(false) => println!("  Display type: BUILT-IN"),
            None => println!("  Display type: UNKNOWN (external property not found)"),
        }
        println!(
            "  enableDither: {}",
            match s.dither {
                Some(true) => "ENABLED",
                Some(false) => "DISABLED",
                None => "NOT FOUND",
            }
        );
    }
}

fn change(enabled: bool) {
    let mut found_external = 0usize;
    let mut changed = 0usize;
    let mut failed = 0usize;
    with_services(|index, external, service| {
        if external == Some(true) {
            found_external += 1;
            let current = read_bool(service, "enableDither");
            if current == Some(!enabled) {
                let kr = set_dither(service, enabled);
                if kr == KERN_SUCCESS {
                    changed += 1;
                    println!(
                        "External display #{}: dithering {}",
                        index,
                        if enabled { "enabled" } else { "disabled" }
                    );
                } else {
                    failed += 1;
                    eprintln!(
                        "External display #{}: failed to change property (IOKit error {}).",
                        index, kr
                    );
                }
            }
        }
    });
    println!(
        "External displays found: {}; properties changed: {}; failures: {}.",
        found_external, changed, failed
    );
}

fn watch() {
    println!("fosxed is watching for external displays. Press Ctrl+C to stop.");
    let mut previous: Option<Vec<DisplayState>> = None;
    loop {
        let states = scan();
        let signature: Vec<DisplayState> = states
            .iter()
            .filter(|s| s.external == Some(true))
            .cloned()
            .collect();
        if previous.as_ref() != Some(&signature) {
            let count = signature.len();
            println!(
                "External display state changed: {} external display service(s) detected.",
                count
            );
            previous = Some(signature);
        }
        // Re-apply on every scan: this also covers driver resets after display reconnects or wake.
        change_silently();
        thread::sleep(Duration::from_secs(5));
    }
}

fn change_silently() {
    with_services(|_, external, service| {
        if external == Some(true) && read_bool(service, "enableDither") == Some(true) {
            let _ = set_dither(service, false);
        }
    });
}

fn agent_paths() -> Option<(PathBuf, PathBuf)> {
    let home = env::var_os("HOME")?;
    let home = PathBuf::from(home);
    Some((
        home.join("Library/LaunchAgents/com.fosxed.agent.plist"),
        home.join("Library/Logs/fosxed.log"),
    ))
}

fn install_agent() -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| e.to_string())?;
    let (plist, log) = agent_paths().ok_or("HOME is not set")?;
    let parent = plist.parent().unwrap();
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(log.parent().unwrap()).map_err(|e| e.to_string())?;
    let uid = unsafe { getuid() };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.fosxed.agent</string>
  <key>ProgramArguments</key><array><string>{}</string><string>watch</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>StandardOutPath</key><string>{}</string>
  <key>StandardErrorPath</key><string>{}</string>
</dict>
</plist>
"#,
        xml_escape(&exe.to_string_lossy()),
        xml_escape(&log.to_string_lossy()),
        xml_escape(&log.to_string_lossy())
    );
    std::fs::write(&plist, xml).map_err(|e| e.to_string())?;
    let _ = Command::new("launchctl")
        .args(["bootout", &format!("gui/{}", uid), plist.to_str().unwrap()])
        .output();
    let output = Command::new("launchctl")
        .args([
            "bootstrap",
            &format!("gui/{}", uid),
            plist.to_str().unwrap(),
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "launchctl bootstrap failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    println!("LaunchAgent installed and started.");
    println!("Log file: {}", log.display());
    Ok(())
}

fn uninstall_agent() -> Result<(), String> {
    let (plist, _) = agent_paths().ok_or("HOME is not set")?;
    let uid = unsafe { getuid() };
    let _ = Command::new("launchctl")
        .args(["bootout", &format!("gui/{}", uid), plist.to_str().unwrap()])
        .status();
    if plist.exists() {
        std::fs::remove_file(&plist).map_err(|e| e.to_string())?;
    }
    println!("LaunchAgent removed.");
    Ok(())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

#[link(name = "System")]
unsafe extern "C" {
    fn getuid() -> u32;
}

fn usage() {
    println!("fosxed — Fix OS X Extended Display\n");
    println!("Control GPU dithering and configure HiDPI on external macOS displays.\n");
    println!("Usage:");
    println!("  fosxed status          Show display services and dithering state");
    println!("  fosxed disable         Disable dithering on external displays");
    println!("  fosxed enable          Enable dithering on external displays");
    println!("  fosxed watch           Monitor display changes and keep dithering disabled");
    println!("  fosxed hidpi [status|plan|install] [--display ID] [--size WIDTHxHEIGHT]");
    println!("  fosxed install-agent   Install and start a per-user LaunchAgent");
    println!("  fosxed uninstall-agent Stop and remove the LaunchAgent");
}

fn main() {
    let command = env::args().nth(1).unwrap_or_else(|| "status".to_string());
    match command.as_str() {
        "status" => print_status(),
        "disable" => change(false),
        "enable" => change(true),
        "watch" => watch(),
        "hidpi" => {
            let args: Vec<_> = env::args().skip(2).collect();
            if let Err(e) = hidpi::run(&args) {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        "install-agent" => {
            if let Err(e) = install_agent() {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        }
        "uninstall-agent" => {
            if let Err(e) = uninstall_agent() {
                eprintln!("Error: {}", e);
                std::process::exit(1);
            }
        }
        "help" | "--help" | "-h" => usage(),
        _ => {
            eprintln!("Unknown command: {}", command);
            usage();
            std::process::exit(2);
        }
    }
}
