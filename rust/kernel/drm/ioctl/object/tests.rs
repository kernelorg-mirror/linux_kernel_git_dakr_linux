// SPDX-License-Identifier: GPL-2.0 OR MIT

#[macros::kunit_tests(rust_drm_ioctl_objects)]
mod suite {
    use crate::{
        bindings,
        device,
        drm::{
            self,
            gem,
            ioctl::{
                self,
                ObjectTable,
                ScopedObject, //
            }, //
        },
        error::from_err_ptr,
        faux,
        prelude::*,
        sync::{
            atomic::{
                Atomic,
                Relaxed, //
            },
            Mutex, //
        }, //
    };
    use core::{
        marker::PhantomData,
        ptr::NonNull, //
    };

    struct State {
        sequence: Atomic<u32>,
        leaf: Atomic<u32>,
        queue: Atomic<u32>,
        vm: Atomic<u32>,
        file: Atomic<u32>,
        registration: Atomic<u32>,
    }

    impl State {
        fn new() -> Self {
            Self {
                sequence: Atomic::new(1),
                leaf: Atomic::new(0),
                queue: Atomic::new(0),
                vm: Atomic::new(0),
                file: Atomic::new(0),
                registration: Atomic::new(0),
            }
        }

        fn record(&self, slot: &Atomic<u32>) {
            slot.store(self.sequence.fetch_add(1, Relaxed), Relaxed);
        }
    }

    struct RegistrationData<'a> {
        state: &'a State,
    }

    impl Drop for RegistrationData<'_> {
        fn drop(&mut self) {
            self.state.record(&self.state.registration);
        }
    }

    #[pin_data]
    struct TestFile<'a> {
        #[pin]
        objects: ScopedObject<FileData<'a>>,
    }

    impl<'reg> TestFile<'reg> {
        fn with_objects<'this, R>(
            &'this self,
            f: impl for<'file> FnOnce(&'this ioctl::Objects<'file, FileData<'reg>>) -> R,
        ) -> R {
            self.objects.with_objects(f)
        }
    }

    #[derive(ioctl::Type)]
    #[ioctl(domain = FileObjects<'_, 'a>)]
    struct FileData<'a> {
        registration: &'a RegistrationData<'a>,
        _invariant: PhantomData<fn(&'a ()) -> &'a ()>,
    }

    impl Drop for FileData<'_> {
        fn drop(&mut self) {
            let state = self.registration.state;
            state.record(&state.file);
        }
    }

    #[pin_data]
    #[derive(ioctl::Domain)]
    struct FileObjects<'file, 'reg> {
        #[pin]
        vms: ObjectTable<Vm<'file, 'reg>>,
        #[pin]
        buffers: ObjectTable<Buffer>,
    }

    struct TestDriver;
    #[pin_data]
    struct GemObject {}

    impl<'a> drm::file::DriverFile<'a> for TestFile<'a> {
        type Driver = TestDriver;

        fn open(
            _device: &drm::Device<TestDriver, drm::Registered>,
            registration: &'a RegistrationData<'a>,
        ) -> impl PinInit<Self, Error> {
            try_pin_init!(Self {
                objects <- ScopedObject::new(Ok(FileData {
                    registration,
                    _invariant: PhantomData,
                })),
            })
        }
    }

    impl gem::DriverObject for GemObject {
        type Driver = TestDriver;
        type Args = ();

        fn new(
            _dev: &drm::Device<TestDriver>,
            _size: usize,
            _args: (),
        ) -> impl PinInit<Self, Error> {
            Ok(Self {})
        }
    }

    #[vtable]
    impl drm::Driver for TestDriver {
        type RegistrationData<'a> = RegistrationData<'a>;
        type File<'a> = TestFile<'a>;
        type Object = gem::shmem::Object<GemObject>;
        type ParentDevice<Ctx: device::DeviceContext> = faux::Device<Ctx>;

        const INFO: drm::DriverInfo = drm::DriverInfo {
            major: 0,
            minor: 0,
            patchlevel: 0,
            name: c"rust_ioctl_test",
            desc: c"Rust ioctl object tests",
        };
        const IOCTLS: &'static [drm::ioctl::DrmIoctlDescriptor] = &[];
        const FEAT_RENDER: bool = true;
    }

    #[derive(ioctl::Type)]
    #[ioctl(domain = VmDomain<'_, 'file, 'reg>)]
    struct Vm<'file, 'reg> {
        file: Pin<&'file FileData<'reg>>,
        value: u32,
        _invariant: PhantomData<fn(&'file ()) -> &'file ()>,
    }

    struct VmCreate {
        vm_id: u32,
        value: u32,
    }

    struct VmAccess {
        vm_id: u32,
        value: u32,
    }

    struct VmDestroy {
        vm_id: u32,
    }

    #[ioctl::handlers(driver = TestDriver, table = vms, handle = vm_id)]
    impl<'file, 'reg> Vm<'file, 'reg> {
        fn new(file: Pin<&'file FileData<'reg>>, value: u32) -> Result<Self> {
            if value == 0 {
                return Err(EINVAL);
            }
            Ok(Self {
                file,
                value,
                _invariant: PhantomData,
            })
        }

        #[ioctl::create]
        fn create(file: Pin<&'file FileData<'reg>>, req: &VmCreate) -> Result<Self> {
            Self::new(file, req.value)
        }

        #[ioctl::access]
        fn read(
            self: Pin<&Self>,
            req: &mut VmAccess,
            _file: &drm::File<TestDriver>,
        ) -> Result<u32> {
            if req.value == u32::MAX {
                return Err(EINVAL);
            }
            req.value = self.value;
            Ok(0)
        }
    }

    impl Drop for Vm<'_, '_> {
        fn drop(&mut self) {
            let state = self.file.registration.state;
            state.record(&state.vm);
        }
    }

    #[pin_data]
    #[derive(ioctl::Domain)]
    struct VmDomain<'vm, 'file, 'reg> {
        #[pin]
        queues: ObjectTable<Queue<'vm, 'file, 'reg>>,
    }

    #[derive(ioctl::Type)]
    struct Buffer {
        value: u32,
    }

    struct Queue<'vm, 'file, 'reg> {
        vm: Pin<&'vm Vm<'file, 'reg>>,
        value: u32,
        _invariant: PhantomData<fn(&'vm ()) -> &'vm ()>,
    }

    struct QueueCreate {
        vm_id: u32,
        queue_id: u32,
        value: u32,
    }

    struct QueueAccess {
        vm_id: u32,
        queue_id: u32,
        value: u32,
    }

    struct QueueDestroy {
        vm_id: u32,
        queue_id: u32,
    }

    #[ioctl::handlers(
        driver = TestDriver,
        table = vms[args.vm_id].queues,
        handle = queue_id,
    )]
    impl<'vm, 'file, 'reg> Queue<'vm, 'file, 'reg> {
        #[ioctl::create]
        fn create(vm: Pin<&'vm Vm<'file, 'reg>>, req: &QueueCreate) -> impl PinInit<Self, Error> {
            if req.value == 0 {
                return Err(EINVAL);
            }
            Ok(Self {
                vm,
                value: req.value,
                _invariant: PhantomData,
            })
        }

        #[ioctl::access]
        fn read(&self, req: &mut QueueAccess) -> Result<u32> {
            req.value = self.value + self.vm.value;
            Ok(0)
        }
    }

    impl Drop for Queue<'_, '_, '_> {
        fn drop(&mut self) {
            let state = self.vm.file.registration.state;
            state.record(&state.queue);
        }
    }

    #[pin_data]
    struct QueueObjects<'queue, 'vm, 'file, 'reg> {
        queue: Pin<&'queue Queue<'vm, 'file, 'reg>>,
        #[pin]
        leaves: ObjectTable<Leaf<'queue, 'vm, 'file, 'reg>>,
    }

    impl<'vm, 'file, 'reg> ioctl::Type for Queue<'vm, 'file, 'reg> {
        type Objects<'queue>
            = QueueObjects<'queue, 'vm, 'file, 'reg>
        where
            Self: 'queue;

        fn new<'queue>(queue: Pin<&'queue Self>) -> impl PinInit<Self::Objects<'queue>, Error> {
            try_pin_init!(QueueObjects {
                queue,
                leaves <- ObjectTable::new(),
            })
        }
    }

    #[derive(ioctl::Type)]
    struct Leaf<'queue, 'vm, 'file, 'reg> {
        queue: Pin<&'queue Queue<'vm, 'file, 'reg>>,
        value: u32,
    }

    impl Drop for Leaf<'_, '_, '_, '_> {
        fn drop(&mut self) {
            let state = self.queue.vm.file.registration.state;
            state.record(&state.leaf);
        }
    }

    fn queue_sum<'vm, 'file, 'reg>(
        first: Pin<&Queue<'vm, 'file, 'reg>>,
        second: Pin<&Queue<'vm, 'file, 'reg>>,
    ) -> u32 {
        assert!(core::ptr::eq(first.vm.get_ref(), second.vm.get_ref()));
        first.value + second.value
    }

    // Owns the test's sole file reference. Close synchronously so Drop observations are immediate.
    struct OpenFile(NonNull<bindings::file>);

    impl OpenFile {
        fn new(dev: &drm::Device<TestDriver, drm::Registered>) -> Result<Self> {
            let raw = dev.as_raw();
            // SAFETY: `dev` is registered and owns a render minor.
            let minor = unsafe { (*raw).render };
            // SAFETY:
            // - The render minor remains alive through `dev`.
            // - `Registered` proves a registration guard is held for the open callback.
            let file =
                from_err_ptr(unsafe { bindings::mock_drm_getfile(minor, bindings::O_RDWR) })?;
            let file = NonNull::new(file).ok_or(ENOMEM)?;

            // Complete the accounting and list insertion normally done by `drm_open()`.
            // SAFETY: `raw` is a valid DRM device and `open_count` is initialized.
            let count = unsafe { &raw mut (*raw).open_count.counter };
            // SAFETY:
            // - `count` is aligned and valid while `dev` is borrowed.
            // - All C accesses use atomic operations.
            unsafe { Atomic::from_ptr(count) }.fetch_add(1, Relaxed);
            // SAFETY: `file` was just allocated by `mock_drm_getfile()`.
            let private: *mut bindings::drm_file = unsafe { (*file.as_ptr()).private_data.cast() };
            // SAFETY: `raw` is valid while `dev` is borrowed.
            let mutex_ptr = unsafe { &raw mut (*raw).filelist_mutex };
            // SAFETY: `filelist_mutex` is initialized and remains valid while `dev` is borrowed.
            let mutex = unsafe { Mutex::from_raw(mutex_ptr) };
            let _guard = mutex.lock();
            // SAFETY: `raw` is valid and the filelist mutex is held.
            let head = unsafe { &raw mut (*raw).filelist };
            // SAFETY: `private` is valid and its unlinked lhead is initialized by drm_file_alloc().
            let entry = unsafe { &raw mut (*private).lhead };
            // SAFETY:
            // - `entry` is initialized, unlinked, and remains valid until close.
            // - `head` is initialized and protected by `_guard`.
            unsafe { bindings::list_add_tail(entry, head) };

            Ok(Self(file))
        }

        fn file<'a>(
            &'a self,
            guard: &'a drm::RegistrationGuard<'_, TestDriver>,
        ) -> &'a drm::File<TestDriver> {
            // SAFETY: `self` owns a live file created by `mock_drm_getfile()`.
            let private: *mut bindings::drm_file =
                unsafe { (*self.0.as_ptr()).private_data.cast() };
            // SAFETY: The DRM file is live and owns a valid minor.
            let minor = unsafe { (*private).minor };
            // SAFETY: The open file keeps its minor and device alive.
            let dev = unsafe { (*minor).dev };
            assert_eq!(dev, guard.as_raw());
            // SAFETY:
            // - `private` is a live file of `TestDriver` for `'a`.
            // - `guard` belongs to this file's device and remains borrowed for `'a`.
            unsafe { drm::File::from_raw(private) }
        }
    }

    impl Drop for OpenFile {
        fn drop(&mut self) {
            // SAFETY:
            // - This owns the only file reference returned by `mock_drm_getfile()`.
            // - The KUnit thread may sleep; cleanup needs no return to userspace.
            unsafe { bindings::__fput_sync(self.0.as_ptr()) };
        }
    }

    fn enter<'a>(
        registration: &'a drm::Registration<'_, TestDriver>,
    ) -> Result<drm::RegistrationGuard<'a, TestDriver>> {
        // SAFETY:
        // - `registration` owns the device for `'a`.
        // - Successful registration satisfies the `Userspace` context.
        let dev: &drm::Device<TestDriver, drm::Userspace> =
            unsafe { drm::Device::from_raw(registration.device().as_raw()) };
        dev.registration_guard().ok_or(ENODEV)
    }

    #[test]
    fn create_access_destroy_and_domains() -> Result {
        let state = State::new();
        let bus = faux::Registration::new(c"rust_ioctl_domains", None)?;
        let dev = drm::UnregisteredDevice::<TestDriver>::new(bus.as_ref())?;
        // SAFETY: `registration` is dropped before `bus` and `state`; it is never forgotten.
        let init = unsafe {
            drm::Registration::new(
                bus.as_ref().as_ref(),
                dev,
                Ok::<_, Error>(RegistrationData { state: &state }),
            )
        };
        let registration = KBox::pin_init(init, GFP_KERNEL)?;
        let guard = enter(&registration)?;
        let open = OpenFile::new(&guard)?;
        let other_open = OpenFile::new(&guard)?;
        let file = open.file(&guard);
        let other_file = other_open.file(&guard);

        file.inner_with(|file| {
            file.objects.with_objects(|objects| -> Result {
                let first = objects
                    .vms
                    .insert(Vm::new(objects.parent(), 10), GFP_KERNEL)?;
                let second = objects
                    .vms
                    .insert(Vm::new(objects.parent(), 20), GFP_KERNEL)?;
                assert_ne!(first, second);
                other_file.inner_with(|other| {
                    other.objects.with_objects(|other| {
                        assert!(other.vms.get(first).is_none());
                    });
                });
                let buffer = objects
                    .buffers
                    .insert(Ok(Buffer { value: 30 }), GFP_KERNEL)?;
                assert_eq!(first, buffer);

                let queue_id = {
                    let vm = objects.vms.get(first).ok_or(ENOENT)?;
                    assert!(core::ptr::eq(vm.file.get_ref(), objects.parent().get_ref()));
                    assert_eq!(
                        vm.value + objects.buffers.get(buffer).ok_or(ENOENT)?.value,
                        40
                    );
                    vm.with_objects(|children| -> Result<u32> {
                        let queue = children.queues.insert(
                            Ok(Queue {
                                vm: children.parent(),
                                value: 2,
                                _invariant: PhantomData,
                            }),
                            GFP_KERNEL,
                        )?;
                        let sibling = children.queues.insert(
                            Ok(Queue {
                                vm: children.parent(),
                                value: 5,
                                _invariant: PhantomData,
                            }),
                            GFP_KERNEL,
                        )?;
                        assert_ne!(queue, sibling);
                        {
                            let first = children.queues.get(queue).ok_or(ENOENT)?;
                            let second = children.queues.get(sibling).ok_or(ENOENT)?;
                            assert_eq!(queue_sum(first.as_pin(), second.as_pin()), 7);
                            first.with_objects(|children| -> Result {
                                let leaf = children.leaves.insert(
                                    Ok(Leaf {
                                        queue: children.queue,
                                        value: 4,
                                    }),
                                    GFP_KERNEL,
                                )?;
                                {
                                    let leaf = children.leaves.get(leaf).ok_or(ENOENT)?;
                                    assert_eq!(
                                        leaf.value
                                            + leaf.queue.value
                                            + leaf.queue.vm.value
                                            + objects.buffers.get(buffer).ok_or(ENOENT)?.value,
                                        46
                                    );
                                    assert_eq!(
                                        leaf.queue.vm.file.registration.state.file.load(Relaxed),
                                        0
                                    );
                                }
                                children.leaves.remove(leaf)?;
                                assert!(children.leaves.get(leaf).is_none());
                                Ok(())
                            })?;
                        }
                        children.queues.remove(queue)?;
                        assert!(children.queues.get(queue).is_none());
                        Ok(queue)
                    })?
                };

                {
                    let vm = objects.vms.get(second).ok_or(ENOENT)?;
                    vm.with_objects(|children| -> Result {
                        let queue = children.queues.insert(
                            Ok(Queue {
                                vm: children.parent(),
                                value: 3,
                                _invariant: PhantomData,
                            }),
                            GFP_KERNEL,
                        )?;
                        assert_eq!(queue, queue_id);
                        let queue = children.queues.get(queue).ok_or(ENOENT)?;
                        assert_eq!(queue.value + queue.vm.value, 23);
                        Ok(())
                    })?;
                }

                objects.buffers.remove(buffer)?;
                objects.vms.remove(first)?;
                assert!(objects.vms.get(first).is_none());
                assert_eq!(objects.vms.remove(first), Err(ENOENT));
                assert_eq!(
                    objects.vms.insert(Vm::new(objects.parent(), 0), GFP_KERNEL),
                    Err(EINVAL)
                );
                let last = objects
                    .vms
                    .insert(Vm::new(objects.parent(), 50), GFP_KERNEL)?;
                assert_eq!(objects.vms.get(last).ok_or(ENOENT)?.value, 50);
                Ok(())
            })
        })?;

        drop(other_open);
        drop(open);
        drop(guard);
        drop(registration);
        assert!(state.file.load(Relaxed) < state.registration.load(Relaxed));
        Ok(())
    }

    #[test]
    fn generated_handlers_route_and_destroy() -> Result {
        let state = State::new();
        let bus = faux::Registration::new(c"rust_ioctl_handlers", None)?;
        let dev = drm::UnregisteredDevice::<TestDriver>::new(bus.as_ref())?;
        // SAFETY: `registration` is dropped before `bus` and `state`; it is never forgotten.
        let init = unsafe {
            drm::Registration::new(
                bus.as_ref().as_ref(),
                dev,
                Ok::<_, Error>(RegistrationData { state: &state }),
            )
        };
        let registration = KBox::pin_init(init, GFP_KERNEL)?;
        let guard = enter(&registration)?;
        let open = OpenFile::new(&guard)?;
        let file = open.file(&guard);

        guard.registration_data_with(|reg| -> Result {
            let create_vm = crate::__drm_ioctl_callback!(VmCreate, Vm::create);
            let access_vm = crate::__drm_ioctl_callback!(VmAccess, Vm::read);
            let create_queue = crate::__drm_ioctl_callback!(QueueCreate, Queue::create);
            let access_queue = crate::__drm_ioctl_callback!(QueueAccess, Queue::read);
            let mut vm = VmCreate {
                vm_id: u32::MAX,
                value: 0,
            };
            assert_eq!(create_vm(&guard, reg, &mut vm, file), Err(EINVAL));
            assert_eq!(vm.vm_id, u32::MAX);
            vm.value = 10;
            create_vm(&guard, reg, &mut vm, file)?;
            let first = vm.vm_id;
            assert_ne!(first, 0);
            assert_ne!(first, u32::MAX);
            vm.value = 20;
            create_vm(&guard, reg, &mut vm, file)?;
            let second = vm.vm_id;
            assert_ne!(first, second);

            let mut read_vm = VmAccess {
                vm_id: first,
                value: u32::MAX,
            };
            assert_eq!(access_vm(&guard, reg, &mut read_vm, file), Err(EINVAL));
            read_vm.value = 0;
            access_vm(&guard, reg, &mut read_vm, file)?;
            assert_eq!(read_vm.value, 10);
            read_vm.vm_id = 0;
            assert_eq!(access_vm(&guard, reg, &mut read_vm, file), Err(ENOENT));

            let mut queue = QueueCreate {
                vm_id: 0,
                queue_id: u32::MAX,
                value: 0,
            };
            assert_eq!(create_queue(&guard, reg, &mut queue, file), Err(ENOENT));
            assert_eq!(queue.queue_id, u32::MAX);
            queue.vm_id = first;
            assert_eq!(create_queue(&guard, reg, &mut queue, file), Err(EINVAL));
            assert_eq!(queue.queue_id, u32::MAX);
            queue.value = 3;
            create_queue(&guard, reg, &mut queue, file)?;
            let queue_id = queue.queue_id;
            queue.vm_id = second;
            queue.value = 7;
            create_queue(&guard, reg, &mut queue, file)?;
            assert_eq!(queue.queue_id, queue_id);

            let mut read_queue = QueueAccess {
                vm_id: first,
                queue_id,
                value: 0,
            };
            access_queue(&guard, reg, &mut read_queue, file)?;
            assert_eq!(read_queue.value, 13);
            read_queue.vm_id = second;
            access_queue(&guard, reg, &mut read_queue, file)?;
            assert_eq!(read_queue.value, 27);

            let destroy_queue = crate::__drm_ioctl_callback!(QueueDestroy, Queue::drop);
            let mut destroy = QueueDestroy {
                vm_id: first,
                queue_id,
            };
            destroy_queue(&guard, reg, &mut destroy, file)?;
            assert_eq!(state.queue.load(Relaxed), 1);
            assert_eq!(destroy_queue(&guard, reg, &mut destroy, file), Err(ENOENT));
            destroy.vm_id = 0;
            assert_eq!(destroy_queue(&guard, reg, &mut destroy, file), Err(ENOENT));

            // The same queue ID in the other VM remains accessible.
            access_queue(&guard, reg, &mut read_queue, file)?;
            assert_eq!(read_queue.value, 27);

            let destroy_vm = crate::__drm_ioctl_callback!(VmDestroy, Vm::drop);
            let mut destroy = VmDestroy { vm_id: second };
            destroy_vm(&guard, reg, &mut destroy, file)?;
            assert_eq!(state.queue.load(Relaxed), 2);
            assert_eq!(state.vm.load(Relaxed), 3);
            assert_eq!(
                access_queue(&guard, reg, &mut read_queue, file),
                Err(ENOENT)
            );
            destroy.vm_id = first;
            destroy_vm(&guard, reg, &mut destroy, file)?;
            assert_eq!(state.vm.load(Relaxed), 4);
            assert_eq!(destroy_vm(&guard, reg, &mut destroy, file), Err(ENOENT));
            assert_eq!(state.sequence.load(Relaxed), 5);
            Ok(())
        })?;

        drop(open);
        drop(guard);
        drop(registration);
        assert_eq!(state.file.load(Relaxed), 5);
        assert_eq!(state.registration.load(Relaxed), 6);
        Ok(())
    }

    fn populate(file: &drm::File<TestDriver>) -> Result {
        file.inner_with(|file| {
            file.objects.with_objects(|objects| {
                let vm = objects
                    .vms
                    .insert(Vm::new(objects.parent(), 10), GFP_KERNEL)?;
                let vm = objects.vms.get(vm).ok_or(ENOENT)?;
                vm.with_objects(|objects| {
                    let queue = objects.queues.insert(
                        Ok(Queue {
                            vm: objects.parent(),
                            value: 20,
                            _invariant: PhantomData,
                        }),
                        GFP_KERNEL,
                    )?;
                    let queue = objects.queues.get(queue).ok_or(ENOENT)?;
                    queue.with_objects(|objects| {
                        objects.leaves.insert(
                            Ok(Leaf {
                                queue: objects.queue,
                                value: 30,
                            }),
                            GFP_KERNEL,
                        )?;
                        Ok(())
                    })
                })
            })
        })
    }

    #[test]
    fn close_drops_children_before_file() -> Result {
        let state = State::new();
        let bus = faux::Registration::new(c"rust_ioctl_close", None)?;
        let dev = drm::UnregisteredDevice::<TestDriver>::new(bus.as_ref())?;
        // SAFETY: `registration` is dropped before `bus` and `state`; it is never forgotten.
        let init = unsafe {
            drm::Registration::new(
                bus.as_ref().as_ref(),
                dev,
                Ok::<_, Error>(RegistrationData { state: &state }),
            )
        };
        let registration = KBox::pin_init(init, GFP_KERNEL)?;
        let guard = enter(&registration)?;
        let open = OpenFile::new(&guard)?;
        populate(open.file(&guard))?;
        drop(guard);
        drop(open);
        assert_eq!(state.leaf.load(Relaxed), 1);
        assert_eq!(state.queue.load(Relaxed), 2);
        assert_eq!(state.vm.load(Relaxed), 3);
        assert_eq!(state.file.load(Relaxed), 4);
        assert_eq!(state.registration.load(Relaxed), 0);
        drop(registration);
        assert_eq!(state.registration.load(Relaxed), 5);
        Ok(())
    }

    #[test]
    fn unregister_drops_objects_before_registration() -> Result {
        let state = State::new();
        let bus = faux::Registration::new(c"rust_ioctl_unplug", None)?;
        let dev = drm::UnregisteredDevice::<TestDriver>::new(bus.as_ref())?;
        // SAFETY: `registration` is dropped before `bus` and `state`; it is never forgotten.
        let init = unsafe {
            drm::Registration::new(
                bus.as_ref().as_ref(),
                dev,
                Ok::<_, Error>(RegistrationData { state: &state }),
            )
        };
        let registration = KBox::pin_init(init, GFP_KERNEL)?;
        let guard = enter(&registration)?;
        let open = OpenFile::new(&guard)?;
        populate(open.file(&guard))?;
        drop(guard);
        drop(registration);
        assert_eq!(state.leaf.load(Relaxed), 1);
        assert_eq!(state.queue.load(Relaxed), 2);
        assert_eq!(state.vm.load(Relaxed), 3);
        assert_eq!(state.file.load(Relaxed), 4);
        assert_eq!(state.registration.load(Relaxed), 5);
        drop(open);
        assert_eq!(state.sequence.load(Relaxed), 6);
        Ok(())
    }
}
