// SPDX-License-Identifier: GPL-2.0

#[macros::kunit_tests(rust_srcu_table)]
mod suite {
    use crate::{
        prelude::*,
        sync::{
            atomic::{
                Acquire,
                Atomic,
                Relaxed,
                Release, //
            },
            Arc,
            WaitQueue, //
        },
        time::{
            delay::fsleep,
            Delta, //
        },
        workqueue,
        xarray::SrcuTable, //
    };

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
    fn lookup_remove_and_table_drop() -> Result {
        let drops = Atomic::new(0);
        let table = KBox::pin_init(SrcuTable::with_limits(1..=2), GFP_KERNEL)?;
        let first = table.insert(
            Ok(Entry {
                drops: &drops,
                value: 10,
            }),
            GFP_KERNEL,
        )?;
        let second = table.insert(
            Ok(Entry {
                drops: &drops,
                value: 20,
            }),
            GFP_KERNEL,
        )?;
        assert_eq!(first, 1);
        assert_eq!(second, 2);

        {
            let first = table.get(first).unwrap();
            let second = table.get(second).unwrap();
            assert_eq!(first.value, 10);
            assert_eq!(second.as_pin().value, 20);
            assert!(table.get(3).is_none());
        }

        assert_eq!(
            table.insert(
                Ok(Entry {
                    drops: &drops,
                    value: 30
                }),
                GFP_KERNEL
            ),
            Err(EBUSY),
        );
        assert_eq!(drops.load(Relaxed), 1);
        table.remove(first)?;
        assert_eq!(drops.load(Relaxed), 2);
        assert!(table.get(first).is_none());
        assert_eq!(table.remove(first), Err(ENOENT));
        let reused = table.insert(
            Ok(Entry {
                drops: &drops,
                value: 40,
            }),
            GFP_KERNEL,
        )?;
        assert_eq!(reused, first);
        assert_eq!(table.get(reused).unwrap().value, 40);

        drop(table);
        assert_eq!(drops.load(Relaxed), 4);
        Ok(())
    }

    #[pin_data]
    struct Partial<'a> {
        first: Entry<'a>,
        #[pin]
        second: u32,
    }

    #[test]
    fn failed_initialization_rolls_back() -> Result {
        let drops = Atomic::new(0);
        let drops_ref = &drops;
        let table = KBox::pin_init(SrcuTable::new(), GFP_KERNEL)?;
        let init = try_pin_init!(Partial {
            first: Entry {
                drops: drops_ref,
                value: 10,
            },
            second <- Err::<u32, Error>(EINVAL),
        });
        assert_eq!(table.insert(init, GFP_KERNEL), Err(EINVAL));
        assert_eq!(drops.load(Relaxed), 1);
        assert!(table.get(1).is_none());

        let id = table.insert(
            try_pin_init!(Partial {
                first: Entry {
                    drops: drops_ref,
                    value: 20
                },
                second: 30,
            }),
            GFP_KERNEL,
        )?;
        assert_eq!(id, 1);
        assert_eq!(table.get(id).unwrap().first.value, 20);
        assert_eq!(table.get(id).unwrap().second, 30);
        drop(table);
        assert_eq!(drops.load(Relaxed), 2);
        Ok(())
    }

    struct SharedEntry {
        drops: Arc<Atomic<u32>>,
        value: u32,
    }

    impl Drop for SharedEntry {
        fn drop(&mut self) {
            self.drops.fetch_add(1, Relaxed);
        }
    }

    #[pin_data]
    struct Shared {
        #[pin]
        table: SrcuTable<SharedEntry>,
        #[pin]
        finished: WaitQueue,
        result: Atomic<i32>,
    }

    #[test]
    fn remove_waits_for_existing_lookup() -> Result {
        let drops = Arc::new(Atomic::new(0), GFP_KERNEL)?;
        let shared = Arc::pin_init(
            try_pin_init!(Shared {
                table <- SrcuTable::new(),
                finished <- crate::new_waitqueue!(),
                result: Atomic::new(i32::MIN),
            }),
            GFP_KERNEL,
        )?;
        let id = shared.table.insert(
            Ok(SharedEntry {
                drops: drops.clone(),
                value: 42,
            }),
            GFP_KERNEL,
        )?;
        let entry = shared.table.get(id).unwrap();
        let worker = shared.clone();
        workqueue::system_dfl().try_spawn(GFP_KERNEL, move || {
            let result = worker
                .table
                .remove(id)
                .map_or_else(|e| e.to_errno(), |()| 0);
            worker.result.store(result, Release);
            worker.finished.wake_up();
        })?;

        // Wait for removal to unlink the entry without requiring removal itself to finish.
        let mut unlinked = false;
        for _ in 0..1000 {
            if shared.table.get(id).is_none() {
                unlinked = true;
                break;
            }
            fsleep(Delta::from_millis(1));
        }
        let result_while_borrowed = shared.result.load(Acquire);
        let drops_while_borrowed = drops.load(Relaxed);
        let value_while_borrowed = entry.value;
        // Release the guard before assertions so the worker can finish on a failing test too.
        drop(entry);
        shared.finished.wait_event_timeout(
            || shared.result.load(Acquire) != i32::MIN,
            Delta::from_millis(5000).to_jiffies_timeout(),
        )?;

        assert!(unlinked);
        assert_eq!(result_while_borrowed, i32::MIN);
        assert_eq!(drops_while_borrowed, 0);
        assert_eq!(value_while_borrowed, 42);
        assert_eq!(shared.result.load(Acquire), 0);
        assert_eq!(drops.load(Relaxed), 1);
        assert!(shared.table.get(id).is_none());
        Ok(())
    }
}
