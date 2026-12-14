//! Promptly return large image-buffer pages after their final owner. On macOS
//! the general heap can keep large, already freed buffers resident; mapped
//! storage is restricted to these sized image/scratch buffers, not the global heap.

use std::ops::{Deref, DerefMut};

use super::WorkError;

pub(crate) enum FloatSamples {
    Heap(Vec<f32>),
    #[cfg(target_os = "macos")]
    Pages(darwin::Pages),
}

impl FloatSamples {
    pub(crate) fn filled(len: usize, value: f32) -> Result<Self, WorkError> {
        let bytes = len
            .checked_mul(size_of::<f32>())
            .ok_or(WorkError::SizeOverflow)?;
        if bytes > isize::MAX as usize {
            return Err(WorkError::SizeOverflow);
        }
        #[cfg(target_os = "macos")]
        if bytes >= 32 * 1024 * 1024 {
            let mut storage = Self::Pages(darwin::Pages::new(len, bytes)?);
            // Anonymous mappings are initially zero. Preserve negative zero if requested.
            if value.to_bits() != 0 {
                storage.fill(value);
            }
            return Ok(storage);
        }
        let mut heap = Vec::new();
        heap.try_reserve_exact(len)
            .map_err(|_| WorkError::AllocationFailed)?;
        heap.resize(len, value);
        Ok(Self::Heap(heap))
    }

    pub(crate) fn try_copy(&self) -> Result<Self, WorkError> {
        let mut output = Self::filled(self.len(), 0.0)?;
        output.copy_from_slice(self);
        Ok(output)
    }
}

impl Deref for FloatSamples {
    type Target = [f32];
    fn deref(&self) -> &[f32] {
        match self {
            Self::Heap(v) => v,
            #[cfg(target_os = "macos")]
            Self::Pages(v) => v.read(),
        }
    }
}

impl DerefMut for FloatSamples {
    fn deref_mut(&mut self) -> &mut [f32] {
        match self {
            Self::Heap(v) => v,
            #[cfg(target_os = "macos")]
            Self::Pages(v) => v.write(),
        }
    }
}

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "Darwin anonymous mapping owned as initialized float samples"
)]
mod darwin {
    use std::ffi::{c_int, c_void};
    use std::ptr::NonNull;

    use super::WorkError;

    // Darwin sys/mman.h; use only on macOS. No file backing or executable pages.
    const READ_WRITE: c_int = 0x01 | 0x02;
    const PRIVATE_ANONYMOUS: c_int = 0x0002 | 0x1000;

    unsafe extern "C" {
        fn mmap(
            addr: *mut c_void,
            bytes: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn munmap(addr: *mut c_void, bytes: usize) -> c_int;
    }

    pub(crate) struct Pages {
        base: NonNull<f32>,
        len: usize,
        bytes: usize,
    }

    // SAFETY: the mapping is private and uniquely owned. Writes require &mut;
    // immutable references cannot outlive the owner or alias a mutable view.
    unsafe impl Send for Pages {}
    unsafe impl Sync for Pages {}

    impl Pages {
        pub(super) fn new(len: usize, bytes: usize) -> Result<Self, WorkError> {
            // SAFETY: len/bytes were checked by the caller; mmap supplies page
            // alignment and freshly initialized anonymous zeroed pages.
            let raw = unsafe {
                mmap(
                    std::ptr::null_mut(),
                    bytes,
                    READ_WRITE,
                    PRIVATE_ANONYMOUS,
                    -1,
                    0,
                )
            };
            if raw.addr() == usize::MAX {
                return Err(WorkError::AllocationFailed);
            }
            let Some(base) = NonNull::new(raw.cast::<f32>()) else {
                // A valid address-zero mapping cannot back a Rust slice.
                let _ = unsafe { munmap(raw, bytes) };
                return Err(WorkError::AllocationFailed);
            };
            Ok(Self { base, len, bytes })
        }

        pub(super) fn read(&self) -> &[f32] {
            // SAFETY: mapping is valid, aligned, initialized and bound to self.
            unsafe { std::slice::from_raw_parts(self.base.as_ptr(), self.len) }
        }

        pub(super) fn write(&mut self) -> &mut [f32] {
            // SAFETY: same bounds as read, and &mut self gives exclusive access.
            unsafe { std::slice::from_raw_parts_mut(self.base.as_ptr(), self.len) }
        }
    }

    impl Drop for Pages {
        fn drop(&mut self) {
            // SAFETY: exactly the address and length owned by this mapping.
            let result = unsafe { munmap(self.base.as_ptr().cast(), self.bytes) };
            debug_assert_eq!(result, 0);
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn large_storage_is_private_and_small_storage_stays_on_heap() {
        assert!(matches!(
            FloatSamples::filled(4, 0.0),
            Ok(FloatSamples::Heap(_))
        ));
        let Ok(mut a) = FloatSamples::filled(8 * 1024 * 1024, 0.0) else {
            panic!("mapped image")
        };
        assert!(matches!(a, FloatSamples::Pages(_)));
        assert_eq!(a[123], 0.0);
        a[123] = -2.0;
        let Ok(mut b) = a.try_copy() else {
            panic!("copy mapped image")
        };
        b[123] = 4.0;
        drop(b);
        assert_eq!(a[123], -2.0);
    }
}
