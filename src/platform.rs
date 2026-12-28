use std::ffi::c_void;

pub(crate) type CFTypeRef = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub(crate) static kCFBooleanTrue: CFTypeRef;
    pub(crate) fn CFRelease(value: CFTypeRef);
}

pub(crate) struct OwnedCf(CFTypeRef);

impl OwnedCf {
    /// Takes ownership of a non-null retained Core Foundation reference.
    pub(crate) unsafe fn from_retained(value: CFTypeRef) -> Option<Self> {
        (!value.is_null()).then(|| Self(value))
    }

    pub(crate) fn as_ptr(&self) -> CFTypeRef {
        self.0
    }
}

impl Drop for OwnedCf {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0) }
    }
}

unsafe extern "C" {
    fn getuid() -> u32;
}

pub(crate) fn uid() -> u32 {
    unsafe { getuid() }
}
