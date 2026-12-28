use std::ffi::c_char;
use std::thread;
use std::time::Duration;

use crate::platform::{kCFBooleanTrue, CFTypeRef, OwnedCf};

type IoObject = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> CFTypeRef;
    fn IOServiceGetMatchingServices(port: u32, matching: CFTypeRef, iterator: *mut IoObject)
        -> i32;
    fn IOIteratorNext(iterator: IoObject) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> i32;
    fn IORegistryEntrySearchCFProperty(
        entry: IoObject,
        plane: *const c_char,
        key: CFTypeRef,
        allocator: CFTypeRef,
        options: u32,
    ) -> CFTypeRef;
    fn IORegistryEntrySetCFProperty(entry: IoObject, key: CFTypeRef, value: CFTypeRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanFalse: CFTypeRef;
    fn CFStringCreateWithCString(
        allocator: CFTypeRef,
        value: *const c_char,
        encoding: u32,
    ) -> CFTypeRef;
    fn CFGetTypeID(value: CFTypeRef) -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFBooleanGetValue(value: CFTypeRef) -> bool;
}

struct Object(IoObject);

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { IOObjectRelease(self.0) };
    }
}

struct ServiceIter(Object);

impl ServiceIter {
    fn open() -> Result<Self, String> {
        let mut iterator = 0;
        let code = unsafe {
            let matching = IOServiceMatching(c"IOMobileFramebufferAP".as_ptr());
            if matching.is_null() {
                return Err("Cannot build IOKit framebuffer match".into());
            }
            // IOKit consumes the matching dictionary, even on failure.
            IOServiceGetMatchingServices(0, matching, &mut iterator)
        };
        match (code, iterator) {
            (0, 0) => Err("IOKit did not return a framebuffer iterator".into()),
            (0, id) => Ok(Self(Object(id))),
            (code, _) => Err(format!(
                "Cannot enumerate framebuffers (IOKit error {code})"
            )),
        }
    }
}

impl Iterator for ServiceIter {
    type Item = Object;

    fn next(&mut self) -> Option<Self::Item> {
        let id = unsafe { IOIteratorNext(self.0 .0) };
        (id != 0).then(|| Object(id))
    }
}

struct Keys {
    external: OwnedCf,
    enabled: OwnedCf,
}

impl Keys {
    fn new() -> Result<Self, String> {
        let key = |name: &std::ffi::CStr| unsafe {
            OwnedCf::from_retained(CFStringCreateWithCString(
                std::ptr::null(),
                name.as_ptr(),
                0x08000100,
            ))
            .ok_or_else(|| format!("Cannot allocate IOKit property key {name:?}"))
        };
        Ok(Self {
            external: key(c"external")?,
            enabled: key(c"enableDither")?,
        })
    }
}

impl Object {
    fn read_bool(&self, key: &OwnedCf) -> Option<bool> {
        const RECURSIVE_AND_PARENTS: u32 = 1 | 2;
        unsafe {
            let value = OwnedCf::from_retained(IORegistryEntrySearchCFProperty(
                self.0,
                c"IOService".as_ptr(),
                key.as_ptr(),
                std::ptr::null(),
                RECURSIVE_AND_PARENTS,
            ))?;
            (CFGetTypeID(value.as_ptr()) == CFBooleanGetTypeID())
                .then(|| CFBooleanGetValue(value.as_ptr()))
        }
    }

    fn set_bool(&self, key: &OwnedCf, enabled: bool) -> Result<(), i32> {
        let code = unsafe {
            let value = if enabled {
                kCFBooleanTrue
            } else {
                kCFBooleanFalse
            };
            IORegistryEntrySetCFProperty(self.0, key.as_ptr(), value)
        };
        if code == 0 {
            Ok(())
        } else {
            Err(code)
        }
    }
}

pub(crate) fn status() -> Result<(), String> {
    let keys = Keys::new()?;
    let mut services = ServiceIter::open()?.peekable();
    println!("fosxed\nDisplay services:");
    if services.peek().is_none() {
        println!("  No IOMobileFramebufferAP services found.");
    }
    for (index, service) in services.enumerate() {
        println!("\nService #{}", index + 1);
        let display_type = match service.read_bool(&keys.external) {
            Some(true) => "EXTERNAL",
            Some(false) => "BUILT-IN",
            None => "UNKNOWN (external property not found)",
        };
        let dither = match service.read_bool(&keys.enabled) {
            Some(true) => "ENABLED",
            Some(false) => "DISABLED",
            None => "NOT FOUND",
        };
        println!("  Display type: {display_type}\n  enableDither: {dither}");
    }
    Ok(())
}

#[derive(Default)]
struct Report {
    external: Vec<(usize, Option<bool>)>,
    changed: usize,
    failed: usize,
}

impl Report {
    fn finish(&self) -> Result<(), String> {
        if self.failed == 0 {
            Ok(())
        } else {
            Err(format!(
                "Failed to change dithering on {} external display service(s)",
                self.failed
            ))
        }
    }
}

fn apply(enabled: bool, verbose: bool) -> Result<Report, String> {
    let keys = Keys::new()?;
    let mut report = Report::default();
    for (index, service) in ServiceIter::open()?.enumerate() {
        if service.read_bool(&keys.external) != Some(true) {
            continue;
        }
        let index = index + 1;
        let current = service.read_bool(&keys.enabled);
        report.external.push((index, current));
        if current != Some(!enabled) {
            continue;
        }
        match service.set_bool(&keys.enabled, enabled) {
            Ok(()) => {
                report.changed += 1;
                if verbose {
                    let state = if enabled { "enabled" } else { "disabled" };
                    println!("External display #{index}: dithering {state}");
                }
            }
            Err(code) => {
                report.failed += 1;
                if verbose {
                    eprintln!("External display #{index}: failed to change property (IOKit error {code}).");
                }
            }
        }
    }
    Ok(report)
}

pub(crate) fn change(enabled: bool) -> Result<(), String> {
    let report = apply(enabled, true)?;
    println!(
        "External displays found: {}; properties changed: {}; failures: {}.",
        report.external.len(),
        report.changed,
        report.failed
    );
    report.finish()
}

pub(crate) fn watch() -> ! {
    println!("fosxed is watching for external displays. Press Ctrl+C to stop.");
    let mut previous = None;
    let mut previous_error = None;
    loop {
        let error = match apply(false, false) {
            Ok(report) => {
                let error = report.finish().err();
                if previous.as_ref() != Some(&report.external) {
                    println!(
                        "External display state changed: {} external display service(s) detected.",
                        report.external.len()
                    );
                    previous = Some(report.external);
                }
                error
            }
            Err(error) => Some(error),
        };
        if previous_error != error {
            if let Some(error) = &error {
                eprintln!("Error: {error}");
            }
            previous_error = error;
        }
        thread::sleep(Duration::from_secs(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_write_failure_is_an_error() {
        assert!(Report::default().finish().is_ok());
        let report = Report {
            changed: 1,
            failed: 1,
            ..Report::default()
        };
        assert!(report.finish().is_err());
    }
}
