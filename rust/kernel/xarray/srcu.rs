// SPDX-License-Identifier: GPL-2.0

use super::{
    AllocKind,
    XArray, //
};
use crate::{
    alloc::Flags,
    prelude::*,
    sync::{
        srcu,
        LockClassKey,
        Srcu, //
    }, //
};
use core::{
    ops::{
        Deref,
        RangeInclusive, //
    },
    ptr::NonNull, //
};

// XArray reserves the low two pointer bits, including for byte-aligned payloads.
#[repr(align(4))]
#[pin_data]
struct Entry<T> {
    #[pin]
    data: T,
}

/// An owning ID table whose entries remain pinned while lookup guards exist.
///
/// Removal and destruction wait for readers and may sleep. An entry must not be removed while
/// the caller holds a guard for this table, even if that guard refers to another entry.
///
/// # Invariants
///
/// - Entries remain foreign-owned until removal followed by an SRCU grace period.
/// - Published entries are never mutably borrowed or replaced in place.
#[pin_data(PinnedDrop)]
pub struct SrcuTable<T: Send + Sync> {
    #[pin]
    entries: XArray<Pin<KBox<Entry<T>>>>,
    #[pin]
    srcu: Srcu,
    #[pin]
    key: LockClassKey,
    limits: RangeInclusive<u32>,
}

impl<T: Send + Sync> SrcuTable<T> {
    pub fn new() -> impl PinInit<Self, Error> {
        Self::with_limits(1..=u32::MAX)
    }

    pub fn with_limits(limits: RangeInclusive<u32>) -> impl PinInit<Self, Error> {
        try_pin_init!(Self {
            key <- LockClassKey::new_dynamic(),
            // SAFETY: The pinned key outlives `srcu`, including its destructor.
            srcu <- unsafe { Srcu::new_with_key(c"srcu_table", key.as_ref()) },
            entries <- XArray::new(AllocKind::Alloc),
            limits,
        })
    }

    pub fn insert(&self, init: impl PinInit<T, Error>, flags: Flags) -> Result<u32> {
        let entry = KBox::pin_init(try_pin_init!(Entry { data <- init }), flags)?;
        let result = self.entries.lock().alloc(entry, self.limits.clone(), flags);
        // An allocation failure returns the entry. Drop it only after releasing the table lock.
        result.map_err(Error::from)
    }

    #[inline]
    pub fn get(&self, id: u32) -> Option<EntryGuard<'_, T>> {
        let guard = self.srcu.read_lock();
        // SAFETY:
        // - `guard` protects this table before lookup and remains active in the returned guard.
        // - Removal waits for this SRCU instance before recovering foreign ownership.
        // - Published entries are never mutably borrowed.
        let entry = unsafe { self.entries.get_unlocked(id as usize) }?;
        let data = entry.with_project_ref(|fields| NonNull::from(fields.data.get_ref()));

        Some(EntryGuard {
            data,
            _guard: guard,
        })
    }

    pub fn remove(&self, id: u32) -> Result {
        let retired = self
            .entries
            .lock()
            .remove_deferred(id as usize)
            .ok_or(ENOENT)?;

        // No table lock is held while waiting for readers or running the driver's destructor.
        self.srcu.synchronize();

        // SAFETY:
        // - The entry was unlinked before this table's SRCU grace period.
        // - All references to its data borrow a guard for this same SRCU instance.
        drop(unsafe { retired.into_inner() });
        Ok(())
    }
}

#[pinned_drop]
impl<T: Send + Sync> PinnedDrop for SrcuTable<T> {
    fn drop(self: Pin<&mut Self>) {
        // Exclusive access excludes new lookups and concurrent removals. A leaked guard must
        // prevent reclamation too, even though waiting for it will never finish.
        self.srcu.synchronize();
    }
}

/// A shared borrow of a pinned table entry, protected until this guard is dropped.
///
/// # Invariants
///
/// - `data` points to a pinned, initialized payload in the table protected by `_guard`.
/// - The allocation remains foreign-owned while `_guard` is active.
#[must_use = "dropping the guard releases protection of the entry"]
pub struct EntryGuard<'a, T> {
    data: NonNull<T>,
    _guard: srcu::Guard<'a>,
}

impl<T> EntryGuard<'_, T> {
    #[inline]
    pub fn as_pin(&self) -> Pin<&T> {
        // SAFETY: By the type invariants, the payload remains pinned while this guard is borrowed.
        unsafe { Pin::new_unchecked(self.deref()) }
    }
}

impl<T> Deref for EntryGuard<'_, T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        // SAFETY: By the type invariants, `_guard` keeps the initialized payload alive.
        unsafe { self.data.as_ref() }
    }
}

#[cfg(CONFIG_RUST_SRCU_TABLE_KUNIT_TEST)]
mod tests;
