// SPDX-License-Identifier: GPL-2.0

// Copyright (C) 2024 Google LLC.

//! Kernel IO callbacks.
//!
//! C headers: [`include/linux/fs.h`](srctree/include/linux/fs.h)

use core::marker::PhantomData;
use core::ptr::NonNull;

use kernel::{
    prelude::*,
    types::ForeignOwnable, //
};

struct FileData<'a, T> {
    ptr: NonNull<c_void>,
    // `Kiocb::file()` must borrow the pointer with the same type that produced it.
    _p: PhantomData<fn(T) -> &'a T>,
}

/// Wrapper for the kernel's `struct kiocb`.
///
/// This pairs the request's file position with the filesystem or driver-specific data `T`
/// associated with the same open file.
///
/// # Invariants
///
/// * `inner` points to a valid `struct kiocb` and this wrapper has exclusive access to `ki_pos`.
/// * `data.ptr` satisfies the safety requirements of [`ForeignOwnable::borrow`] for `T` and `'a`.
pub struct Kiocb<'a, T> {
    inner: NonNull<bindings::kiocb>,
    data: FileData<'a, T>,
}

impl<'a, T: ForeignOwnable> Kiocb<'a, T> {
    /// Create a `Kiocb` from an I/O request and its associated file data.
    ///
    /// # Safety
    ///
    /// For the duration of `'a`, `kiocb` must point to a valid `struct kiocb` and its
    /// `ki_pos` field must only be accessed through the returned `Kiocb`.
    ///
    /// `data` must have been returned by `T::into_foreign` for this file. The file data
    /// must remain foreign-owned and must not be mutably borrowed for the duration of `'a`.
    pub unsafe fn from_raw(kiocb: *mut bindings::kiocb, data: *mut c_void) -> Self {
        // INVARIANT: The caller guarantees that `kiocb` is valid, that we have
        // exclusive access to `ki_pos`, and that `data` can be borrowed with
        // `T::borrow` for `'a`.
        Self {
            // SAFETY: If a pointer is valid it is not null.
            inner: unsafe { NonNull::new_unchecked(kiocb) },
            data: FileData {
                // SAFETY: `data` comes from `T::into_foreign`, which never returns null.
                ptr: unsafe { NonNull::new_unchecked(data) },
                _p: PhantomData,
            },
        }
    }

    /// Access the underlying `struct kiocb` directly.
    pub fn as_raw(&self) -> *mut bindings::kiocb {
        self.inner.as_ptr()
    }

    /// Get the filesystem or driver specific data associated with the file.
    pub fn file(&self) -> <T as ForeignOwnable>::Borrowed<'a> {
        // SAFETY: By the type invariant, `data.ptr` can be borrowed for `'a`.
        unsafe { T::borrow(self.data.ptr.as_ptr()) }
    }

    /// Gets the current value of `ki_pos`.
    pub fn ki_pos(&self) -> i64 {
        // SAFETY: We have shared access to the kiocb, so we can read its `ki_pos` field.
        unsafe { (*self.as_raw()).ki_pos }
    }

    /// Gets a mutable reference to the `ki_pos` field.
    pub fn ki_pos_mut(&mut self) -> &mut i64 {
        // SAFETY: We have exclusive access to `ki_pos` by the type invariant.
        unsafe { &mut (*self.as_raw()).ki_pos }
    }
}
