// SPDX-License-Identifier: GPL-2.0

#[macros::kunit_tests(rust_xarray)]
mod suite {
    use crate::{
        prelude::*,
        sync::atomic::{
            Atomic,
            Relaxed, //
        },
        xarray::{
            AllocKind,
            XArray, //
        }, //
    };
    use core::{
        ops::RangeInclusive,
        ptr, //
    };

    #[test]
    fn allocation_limits_and_reuse() {
        let array = KBox::pin_init(XArray::new(AllocKind::Alloc1), GFP_KERNEL).unwrap();
        let first = KBox::new(10u32, GFP_KERNEL).unwrap();
        let second = KBox::new(20u32, GFP_KERNEL).unwrap();

        let result = array.lock().alloc(first, 2..=3, GFP_KERNEL);
        assert_eq!(result.map_err(Error::from), Ok(2));
        let result = array.lock().alloc(second, 2..=3, GFP_KERNEL);
        assert_eq!(result.map_err(Error::from), Ok(3));

        let third = KBox::new(30u32, GFP_KERNEL).unwrap();
        let ptr = ptr::from_ref(&*third);
        let result = array.lock().alloc(third, 2..=3, GFP_KERNEL);
        let error = result.err().unwrap();
        assert_eq!(error.error, EBUSY);
        assert_eq!(ptr::from_ref(&*error.value), ptr);
        assert_eq!(*error.value, 30);

        let removed = array.lock().remove(2).unwrap();
        assert_eq!(*removed, 10);
        drop(removed);
        let result = array.lock().alloc(error.value, 2..=3, GFP_KERNEL);
        assert_eq!(result.map_err(Error::from), Ok(2));
        assert_eq!(array.lock().get(2).copied(), Some(30));
        assert_eq!(array.lock().get(3).copied(), Some(20));

        let invalid = KBox::new(40u32, GFP_KERNEL).unwrap();
        let ptr = ptr::from_ref(&*invalid);
        let result = array
            .lock()
            .alloc(invalid, RangeInclusive::new(3, 2), GFP_KERNEL);
        let error = result.err().unwrap();
        assert_eq!(error.error, EINVAL);
        assert_eq!(ptr::from_ref(&*error.value), ptr);
        assert_eq!(*error.value, 40);
    }

    struct Entry<'a> {
        drops: &'a Atomic<u32>,
        value: u32,
    }

    impl Drop for Entry<'_> {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Relaxed);
        }
    }

    #[test]
    fn deferred_removal_preserves_borrow() {
        let drops = Atomic::new(0);
        let array = KBox::pin_init(XArray::new(AllocKind::Alloc1), GFP_KERNEL).unwrap();
        let entry = KBox::new(
            Entry {
                drops: &drops,
                value: 42,
            },
            GFP_KERNEL,
        )
        .unwrap();
        let result = array.lock().alloc(entry, 1..=1, GFP_KERNEL);
        assert_eq!(result.map_err(Error::from), Ok(1));

        let retired = {
            // SAFETY:
            // - Only this thread accesses the array, and no mutable entry borrow is created.
            // - Ownership remains foreign until `into_inner()` below, after this borrow ends.
            let borrowed = unsafe { array.get_unlocked(1) }.unwrap();
            let retired = array.lock().remove_deferred(1).unwrap();

            assert!(array.lock().get(1).is_none());
            assert_eq!(drops.load(Relaxed), 0);
            assert_eq!(borrowed.value, 42);
            retired
        };

        drop(array);
        assert_eq!(drops.load(Relaxed), 0);

        // SAFETY:
        // - The only lookup and its borrow ended above.
        // - No other thread can access this entry.
        let entry = unsafe { retired.into_inner() };
        assert_eq!(entry.value, 42);
        assert_eq!(drops.load(Relaxed), 0);
        drop(entry);
        assert_eq!(drops.load(Relaxed), 1);
    }
}
