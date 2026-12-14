// SPDX-License-Identifier: GPL-2.0

// Copyright (C) 2024 Google LLC.

//! Miscdevice support.
//!
//! C headers: [`include/linux/miscdevice.h`](srctree/include/linux/miscdevice.h).
//!
//! Reference: <https://www.kernel.org/doc/html/latest/driver-api/misc_devices.html>

use crate::{
    bindings,
    container_of,
    device::{
        Bound,
        Device, //
    },
    error::to_result,
    fs::{
        File,
        Kiocb, //
    },
    iov::{
        IovIterDest,
        IovIterSource, //
    },
    mm::virt::VmaNew,
    prelude::*,
    seq_file::SeqFile,
    types::{
        ForeignOwnable,
        Opaque, //
    }, //
};
use core::{
    marker::PhantomData,
    ops::Deref, //
};

/// Options for creating a misc device.
#[derive(Copy, Clone)]
pub struct MiscDeviceOptions<'a> {
    /// The name of the miscdevice.
    name: &'static CStr,
    /// The parent device, if any.
    parent: Option<&'a Device<Bound>>,
    /// Optional instance ID appended to the device name.
    id: Option<u32>,
}

impl<'a> MiscDeviceOptions<'a> {
    /// Create options for a misc device without a parent.
    pub const fn new(name: &'static CStr) -> Self {
        Self {
            name,
            parent: None,
            id: None,
        }
    }

    /// Create options for a misc device with the given parent.
    pub fn new_with_parent(name: &'static CStr, parent: &'a Device<Bound>) -> Self {
        Self {
            parent: Some(parent),
            ..Self::new(name)
        }
    }

    /// Append the decimal instance ID to the device name at registration.
    #[must_use]
    pub const fn with_id(mut self, id: u32) -> Self {
        self.id = Some(id);
        self
    }

    /// Create a raw `struct miscdev` ready for registration.
    ///
    /// This does not take a reference to the parent device.
    pub fn into_raw<T: MiscDevice>(self) -> bindings::miscdevice {
        let mut result: bindings::miscdevice = pin_init::zeroed();
        result.minor = bindings::MISC_DYNAMIC_MINOR as ffi::c_int;
        result.name = self.name.as_char_ptr();
        result.ops = MiscdeviceVTable::<T>::build();
        if let Some(parent) = self.parent {
            result.parent = parent.as_raw();
        }
        if let Some(id) = self.id {
            // SAFETY: `result` is a valid, unregistered misc device exclusively owned here.
            unsafe { bindings::miscdevice_set_id(&mut result, id) };
        }
        result
    }
}

/// A registration of a miscdevice.
///
/// If the misc device has a parent, `'a` ties the registration to the parent's driver binding.
///
/// # Invariants
///
/// - `inner` contains a `struct miscdevice` that is registered using
///   `misc_register()`.
/// - The registration data and class device remain valid throughout all callbacks,
///   including calls to [`MiscDevice::close`] during deregistration.
/// - Deregistration occurs exactly once in [`Drop`] via `misc_deregister()`.
/// - `inner` wraps a valid, pinned `miscdevice` created using
///   [`MiscDeviceOptions::into_raw`].
#[repr(C)]
#[pin_data(PinnedDrop)]
pub struct MiscDeviceRegistration<'a, T> {
    #[pin]
    inner: Opaque<bindings::miscdevice>,
    #[pin]
    #[borrowed]
    data: T,
    _parent: PhantomData<&'a Device<Bound>>,
}

// SAFETY: It is allowed to call `misc_deregister` on a different thread from where you called
// `misc_register`, and `T` is `Send`.
unsafe impl<T: Send> Send for MiscDeviceRegistration<'_, T> {}
// SAFETY: All `&self` methods on this type are written to ensure that it is safe to call them in
// parallel, and `T` is `Sync`.
unsafe impl<T: Sync> Sync for MiscDeviceRegistration<'_, T> {}

impl<'a, T: MiscDevice> MiscDeviceRegistration<'a, T> {
    /// Register a misc device.
    ///
    /// # Safety
    ///
    /// The caller must not `mem::forget()` the returned [`MiscDeviceRegistration`] or otherwise
    /// prevent its [`Drop`] implementation from running.
    pub unsafe fn new(
        opts: MiscDeviceOptions<'a>,
        data: impl PinInit<T, Error>,
    ) -> impl PinInit<Self, Error> {
        try_pin_init!(Self {
            data <- data,
            _parent: PhantomData,
            inner <- Opaque::try_ffi_init(move |slot: *mut bindings::miscdevice| {
                // SAFETY: The initializer can write to the provided `slot`.
                unsafe { slot.write(opts.into_raw::<T>()) };

                // SAFETY: We just wrote the misc device options to the slot. The miscdevice will
                // get unregistered before `slot` is deallocated because the memory is pinned and
                // the caller guarantees that the destructor of this type will run.
                // `_parent` ensures that any parent stays bound until deregistration.
                //
                // The `data` field is already initialized and `T: Sync` permits shared access
                // from callbacks. `misc_deregister` in `PinnedDrop::drop` ensures all callbacks
                // have finished before `data` is dropped.
                //
                // INVARIANT: If this returns `Ok(())`, then the `slot` will contain a registered
                // misc device.
                to_result(unsafe { bindings::misc_register(slot) })
            }),
        })
    }

    /// Borrows the registration from a misc device callback.
    ///
    /// # Safety
    ///
    /// `reg_desc` must be the registration descriptor passed to a `misc_ops` callback for
    /// `T`. The borrow must end when the callback returns, except that `open` may let the
    /// file data borrow the registration until the corresponding `close` returns.
    unsafe fn from_raw(reg_desc: *mut bindings::miscdevice) -> &'a Self {
        let ptr = Opaque::cast_from(reg_desc);
        // SAFETY: `reg_desc` points to the pinned `inner` field of `Self`. The misc core
        // finishes all callbacks before `data` is dropped and `T: Sync` permits shared access.
        unsafe { &*container_of!(ptr, Self, inner) }
    }

    /// Returns a raw pointer to the misc device.
    pub fn as_raw(&self) -> *mut bindings::miscdevice {
        self.inner.get()
    }

    /// Access the `this_device` field.
    pub fn device(&self) -> &Device {
        // SAFETY: The misc core initializes `this_device` before publishing the registration
        // and drops its reference only after all callbacks, including `close`, have returned.
        unsafe { Device::from_raw((*self.as_raw()).this_device) }
    }
}

impl<T> Deref for MiscDeviceRegistration<'_, T> {
    type Target = T;
    #[inline]
    fn deref(&self) -> &T {
        &self.data
    }
}

#[pinned_drop]
impl<T> PinnedDrop for MiscDeviceRegistration<'_, T> {
    fn drop(self: Pin<&mut Self>) {
        // SAFETY: We know that the device is registered by the type invariants.
        unsafe { bindings::misc_deregister(self.inner.get()) };
    }
}

/// Trait implemented by the data stored in a [`MiscDeviceRegistration`].
///
/// Each callback can access the data shared by all open files by dereferencing the
/// registration, and the class device via [`MiscDeviceRegistration::device`].
#[vtable]
pub trait MiscDevice: Sized + Sync {
    /// The type of the data stored in each file for this miscdevice.
    ///
    /// This type must be pointer-sized, so it will usually be a [`KBox`] or [`Arc`].
    ///
    /// The file data may borrow from the registration for `'a`. The misc core calls
    /// [`Self::close`] before the registration data is dropped, even if the file
    /// remains open during deregistration.
    ///
    /// [`Arc`]: crate::sync::Arc
    type File<'a>: ForeignOwnable + Send + Sync + 'a
    where
        Self: 'a;

    /// Called when the misc device is opened.
    ///
    /// The returned pointer will be stored as the private data for the file.
    fn open<'a>(
        _misc: &'a MiscDeviceRegistration<'_, Self>,
        _file: &File,
    ) -> Result<Self::File<'a>>;

    /// Called once per successful [`Self::open`] on final file release or device deregistration,
    /// whichever happens first. The underlying [`File`] may already have been released.
    fn close<'a>(_misc: &MiscDeviceRegistration<'_, Self>, data: Self::File<'a>)
    where
        Self: 'a,
    {
        drop(data);
    }

    /// Handle for mmap.
    ///
    /// This function is invoked when a user space process invokes the `mmap` system call on
    /// `file`. The function is a callback that is part of the VMA initializer. The kernel will do
    /// initial setup of the VMA before calling this function. The function can then interact with
    /// the VMA initialization by calling methods of `vma`. If the function does not return an
    /// error, the kernel will complete initialization of the VMA according to the properties of
    /// `vma`.
    #[optional]
    fn mmap<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _data: <Self::File<'a> as ForeignOwnable>::Borrowed<'_>,
        _file: &File,
        _vma: &VmaNew,
    ) -> Result
    where
        Self: 'a;

    /// Read from this miscdevice.
    #[optional]
    fn read_iter<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _kiocb: Kiocb<'_, Self::File<'a>>,
        _iov: &mut IovIterDest<'_>,
    ) -> Result<usize>
    where
        Self: 'a;

    /// Write to this miscdevice.
    #[optional]
    fn write_iter<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _kiocb: Kiocb<'_, Self::File<'a>>,
        _iov: &mut IovIterSource<'_>,
    ) -> Result<usize>
    where
        Self: 'a;

    /// Handler for ioctls.
    ///
    /// The `cmd` argument is usually manipulated using the utilities in [`kernel::ioctl`].
    ///
    /// [`kernel::ioctl`]: mod@crate::ioctl
    #[optional]
    fn ioctl<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _data: <Self::File<'a> as ForeignOwnable>::Borrowed<'_>,
        _file: &File,
        _cmd: u32,
        _arg: usize,
    ) -> Result<isize>
    where
        Self: 'a;

    /// Handler for ioctls.
    ///
    /// Used for 32-bit userspace on 64-bit platforms.
    ///
    /// By default, `misc_compat_ptr_ioctl` forwards commands to [`Self::ioctl`]. This is
    /// suitable when command numbers match and each command either ignores its argument
    /// or takes a pointer to data with the same layout in both ABIs.
    #[cfg(CONFIG_COMPAT)]
    #[optional]
    fn compat_ioctl<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _data: <Self::File<'a> as ForeignOwnable>::Borrowed<'_>,
        _file: &File,
        _cmd: u32,
        _arg: usize,
    ) -> Result<isize>
    where
        Self: 'a;

    /// Show info for this fd.
    #[optional]
    fn show_fdinfo<'a>(
        _misc: &MiscDeviceRegistration<'_, Self>,
        _data: <Self::File<'a> as ForeignOwnable>::Borrowed<'_>,
        _m: &SeqFile,
        _file: &File,
    ) where
        Self: 'a;
}

/// The `struct misc_ops` callbacks for a Rust miscdevice.
struct MiscdeviceVTable<T: MiscDevice>(PhantomData<T>);

impl<T: MiscDevice> MiscdeviceVTable<T> {
    /// # Safety
    ///
    /// `reg_desc` must be the descriptor of a `MiscDeviceRegistration<T>` and `mfile` must
    /// be the `struct misc_file` being opened for that registration.
    unsafe extern "C" fn open(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
    ) -> c_int {
        // SAFETY: The misc core provides the file being opened and its inode.
        let raw_file = unsafe { (*mfile).file };
        // SAFETY: Both the file and its inode are valid for the duration of this call.
        let ret = unsafe { bindings::generic_file_open((*raw_file).f_inode, raw_file) };
        if ret != 0 {
            return ret;
        }

        // SAFETY: On success, the misc core calls `close` before `misc_deregister` returns,
        // so the file data can borrow the pinned registration until `close` returns.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };

        // SAFETY:
        // * This underlying file is valid for (much longer than) the duration of `T::open`.
        // * There is no active fdget_pos region on the file on this thread.
        let file = unsafe { File::from_raw_file(raw_file) };

        let ptr = match T::open(misc, file) {
            Ok(ptr) => ptr,
            Err(err) => return err.to_errno(),
        };

        // SAFETY: We have exclusive access to `driver_priv` until `open` returns.
        unsafe { (*mfile).driver_priv = ptr.into_foreign() };

        0
    }

    /// # Safety
    ///
    /// `mfile` must be a file successfully opened by `Self::open` for `reg_desc` and being
    /// closed by the misc core.
    unsafe extern "C" fn close(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
    ) {
        // SAFETY: The registration remains valid even when `misc_deregister` calls `close`.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: The misc core calls `close` exactly once after all other callbacks for this
        // file have completed. We can reclaim the file data stored by `open`.
        let data = unsafe { T::File::from_foreign((*mfile).driver_priv) };
        T::close(misc, data);
    }

    /// # Safety
    ///
    /// `kiocb` must be a valid request for `mfile` opened by `Self::open` for `reg_desc`,
    /// with exclusive access to `ki_pos`. `iter` must be a valid `struct iov_iter` for writing.
    unsafe extern "C" fn read_iter(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        kiocb: *mut bindings::kiocb,
        iter: *mut bindings::iov_iter,
    ) -> isize {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: The request refers to a valid open file.
        let data = unsafe { (*mfile).driver_priv };
        // SAFETY: The caller provides a valid request with exclusive access to `ki_pos`.
        // `open` stored the result of `into_foreign` and `close` cannot run until we return.
        let kiocb = unsafe { Kiocb::from_raw(kiocb, data) };
        // SAFETY: This is a valid `struct iov_iter` for writing.
        let iov = unsafe { IovIterDest::from_raw(iter) };

        match T::read_iter(misc, kiocb, iov) {
            Ok(res) => res as isize,
            Err(err) => err.to_errno() as isize,
        }
    }

    /// # Safety
    ///
    /// `kiocb` must be a valid request for `mfile` opened by `Self::open` for `reg_desc`,
    /// with exclusive access to `ki_pos`. `iter` must be a valid `struct iov_iter` for reading.
    unsafe extern "C" fn write_iter(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        kiocb: *mut bindings::kiocb,
        iter: *mut bindings::iov_iter,
    ) -> isize {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: The request refers to a valid open file.
        let data = unsafe { (*mfile).driver_priv };
        // SAFETY: The caller provides a valid request with exclusive access to `ki_pos`.
        // `open` stored the result of `into_foreign` and `close` cannot run until we return.
        let kiocb = unsafe { Kiocb::from_raw(kiocb, data) };
        // SAFETY: This is a valid `struct iov_iter` for reading.
        let iov = unsafe { IovIterSource::from_raw(iter) };

        match T::write_iter(misc, kiocb, iov) {
            Ok(res) => res as isize,
            Err(err) => err.to_errno() as isize,
        }
    }

    /// # Safety
    ///
    /// For the duration of `'a`, `mfile` must be in a callback after a successful `Self::open`
    /// and before `Self::close`. Any active `fdget_pos` calls on the file must hold `f_pos_lock`.
    ///
    /// The caller must pass the file data to a callback generic over `'reg`, since
    /// `T::File<'reg>` may be invariant in the lifetime of the registration borrow.
    unsafe fn borrow_file<'a, 'reg: 'a>(
        mfile: *mut bindings::misc_file,
    ) -> (<T::File<'reg> as ForeignOwnable>::Borrowed<'a>, &'a File)
    where
        T: 'reg,
    {
        // SAFETY: `open` stored the result of `into_foreign` in `driver_priv` and the misc
        // core waits for this callback to finish before invoking `close`.
        let data = unsafe { T::File::borrow((*mfile).driver_priv) };
        // SAFETY: The misc core provides a live file for the duration of the callback and
        // the caller guarantees that there are no unlocked `fdget_pos` calls.
        let file = unsafe { File::from_raw_file((*mfile).file) };

        (data, file)
    }

    /// # Safety
    ///
    /// `mfile` must be a file opened by `Self::open` for `reg_desc` and `vma` must be a VMA
    /// being initialized for that file.
    unsafe extern "C" fn mmap(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        vma: *mut bindings::vm_area_struct,
    ) -> c_int {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: `mmap` runs between `open` and `close` and does not use `fdget_pos`.
        let (data, file) = unsafe { Self::borrow_file(mfile) };
        // SAFETY: The caller provides a vma that is undergoing initial VMA setup.
        let area = unsafe { VmaNew::from_raw(vma) };

        match T::mmap(misc, data, file, area) {
            Ok(()) => 0,
            Err(err) => err.to_errno(),
        }
    }

    /// # Safety
    ///
    /// `mfile` must be a valid file opened by `Self::open` for `reg_desc`.
    unsafe extern "C" fn ioctl(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        cmd: c_uint,
        arg: c_ulong,
    ) -> c_long {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: `ioctl` runs between `open` and `close` and does not use `fdget_pos`.
        let (data, file) = unsafe { Self::borrow_file(mfile) };

        match T::ioctl(misc, data, file, cmd, arg) {
            Ok(ret) => ret as c_long,
            Err(err) => err.to_errno() as c_long,
        }
    }

    /// # Safety
    ///
    /// `mfile` must be a valid file opened by `Self::open` for `reg_desc`.
    #[cfg(CONFIG_COMPAT)]
    unsafe extern "C" fn compat_ioctl(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        cmd: c_uint,
        arg: c_ulong,
    ) -> c_long {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: `compat_ioctl` runs between `open` and `close` and does not use `fdget_pos`.
        let (data, file) = unsafe { Self::borrow_file(mfile) };

        match T::compat_ioctl(misc, data, file, cmd, arg) {
            Ok(ret) => ret as c_long,
            Err(err) => err.to_errno() as c_long,
        }
    }

    /// # Safety
    ///
    /// - `mfile` must be a valid file opened by `Self::open` for `reg_desc`.
    /// - `seq_file` must be a valid `struct seq_file` that we can write to.
    unsafe extern "C" fn show_fdinfo(
        reg_desc: *mut bindings::miscdevice,
        mfile: *mut bindings::misc_file,
        seq_file: *mut bindings::seq_file,
    ) {
        // SAFETY: The misc core keeps the registration alive for this callback.
        let misc = unsafe { MiscDeviceRegistration::from_raw(reg_desc) };
        // SAFETY: `show_fdinfo` runs between `open` and `close` and does not use `fdget_pos`.
        let (data, file) = unsafe { Self::borrow_file(mfile) };
        // SAFETY: The caller ensures that the pointer is valid and exclusive for the duration in
        // which this method is called.
        let m = unsafe { SeqFile::from_raw(seq_file) };

        T::show_fdinfo(misc, data, m, file);
    }

    const VTABLE: bindings::misc_ops = bindings::misc_ops {
        open: Some(Self::open),
        close: Some(Self::close),
        read_iter: if T::HAS_READ_ITER {
            Some(Self::read_iter)
        } else {
            None
        },
        write_iter: if T::HAS_WRITE_ITER {
            Some(Self::write_iter)
        } else {
            None
        },
        ioctl: if T::HAS_IOCTL {
            Some(Self::ioctl)
        } else {
            None
        },
        #[cfg(CONFIG_COMPAT)]
        compat_ioctl: if T::HAS_COMPAT_IOCTL {
            Some(Self::compat_ioctl)
        } else if T::HAS_IOCTL {
            Some(bindings::misc_compat_ptr_ioctl)
        } else {
            None
        },
        #[cfg(not(CONFIG_COMPAT))]
        compat_ioctl: None,
        mmap: if T::HAS_MMAP { Some(Self::mmap) } else { None },
        show_fdinfo: if T::HAS_SHOW_FDINFO {
            Some(Self::show_fdinfo)
        } else {
            None
        },
    };

    const fn build() -> &'static bindings::misc_ops {
        &Self::VTABLE
    }
}
