// SPDX-License-Identifier: GPL-2.0 OR MIT

//! Optional ownership and parent borrowing for DRM ioctl objects.

use crate::{
    alloc::Flags,
    prelude::*,
    xarray::{
        EntryGuard,
        SrcuTable, //
    }, //
};
use core::ops::Deref;

pub trait Type: Sized + Send + Sync {
    type Objects<'a>: Send + Sync
    where
        Self: 'a;

    fn new<'a>(parent: Pin<&'a Self>) -> impl PinInit<Self::Objects<'a>, Error>;
}

// INVARIANT: `children` borrows pinned `data` and is destroyed before `data`.
#[pin_data]
pub struct ScopedObject<T>
where
    T: Type,
{
    #[pin]
    #[uses('data: invariant)]
    children: Objects<'data, T>,
    #[pin]
    data: T,
}

// The generated auto-trait bounds quantify over all hidden lifetimes, which would require
// non-'static payloads to be 'static. The trait already provides the bounds for the actual lifetime.
// SAFETY:
// - `Type` requires the payload to be `Send`.
// - `Type` requires its child storage to be `Send` for the stored parent lifetime.
// - The stored parent reference is `Send` because `Type` also requires the payload to be `Sync`.
unsafe impl<T: Type> Send for ScopedObject<T> {}

// SAFETY:
// - `Type` requires the payload to be `Sync`, so its stored shared reference is also `Sync`.
// - `Type` requires its child storage to be `Sync` for the stored parent lifetime.
unsafe impl<T: Type> Sync for ScopedObject<T> {}

impl<T: Type> ScopedObject<T> {
    pub fn new(init: impl PinInit<T, Error>) -> impl PinInit<Self, Error> {
        try_pin_init!(Self {
            data <- init,
            children <- Objects::new(data),
        })
    }

    #[inline]
    pub fn data(self: Pin<&Self>) -> Pin<&T> {
        let data = &self.get_ref().data;
        // SAFETY: `data` is a structurally pinned field of `self`.
        unsafe { Pin::new_unchecked(data) }
    }

    #[inline]
    pub fn with_objects<'this, R>(
        &'this self,
        f: impl for<'a> FnOnce(&'this Objects<'a, T>) -> R,
    ) -> R {
        self.with_children(f)
    }
}

// A concrete parent reference supplies `T: 'a` to the higher-ranked accessor. Using the associated
// type directly in that accessor would currently require `T: 'static`.
#[pin_data]
pub struct Objects<'a, T: Type> {
    parent: Pin<&'a T>,
    #[pin]
    data: T::Objects<'a>,
}

impl<'a, T: Type> Objects<'a, T> {
    fn new(parent: Pin<&'a T>) -> impl PinInit<Self, Error> {
        try_pin_init!(Self {
            data <- T::new(parent),
            parent,
        })
    }

    #[inline]
    pub fn parent(&self) -> Pin<&'a T> {
        self.parent
    }
}

impl<'a, T: Type> Deref for Objects<'a, T> {
    type Target = T::Objects<'a>;

    #[inline]
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

#[pin_data]
pub struct ObjectTable<T: Type> {
    #[pin]
    entries: SrcuTable<ScopedObject<T>>,
}

impl<T: Type> ObjectTable<T> {
    pub fn new() -> impl PinInit<Self, Error> {
        try_pin_init!(Self {
            entries <- SrcuTable::new(),
        })
    }

    pub fn insert(&self, init: impl PinInit<T, Error>, flags: Flags) -> Result<u32> {
        self.entries.insert(ScopedObject::new(init), flags)
    }

    #[inline]
    pub fn get(&self, id: u32) -> Option<ObjectGuard<'_, T>> {
        Some(ObjectGuard {
            entry: self.entries.get(id)?,
        })
    }

    pub fn remove(&self, id: u32) -> Result {
        self.entries.remove(id)
    }
}

#[must_use = "the object is protected only while this guard is held"]
pub struct ObjectGuard<'a, T: Type> {
    entry: EntryGuard<'a, ScopedObject<T>>,
}

impl<T: Type> ObjectGuard<'_, T> {
    #[inline]
    pub fn as_pin(&self) -> Pin<&T> {
        self.entry.as_pin().data()
    }

    #[inline]
    pub fn with_objects<'this, R>(
        &'this self,
        f: impl for<'a> FnOnce(&'this Objects<'a, T>) -> R,
    ) -> R {
        self.entry.with_objects(f)
    }
}

impl<T: Type> Deref for ObjectGuard<'_, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        self.as_pin().get_ref()
    }
}

#[cfg(CONFIG_RUST_DRM_IOCTL_KUNIT_TEST)]
mod tests;
