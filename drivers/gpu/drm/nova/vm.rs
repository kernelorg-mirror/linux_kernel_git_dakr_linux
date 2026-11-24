// SPDX-License-Identifier: GPL-2.0

//! Example VM ioctls. Hardware address spaces and mappings are not implemented yet.

use kernel::{
    drm::{
        self,
        gem::BaseObject,
        ioctl, //
    },
    prelude::*,
    uapi, //
};

use crate::{
    channel::Channel,
    driver::NovaDriver,
    file::FileData,
    gem::NovaObject, //
};

const PAGE_SIZE: u64 = 0x1000;

#[derive(ioctl::Type)]
#[ioctl(domain = VmDomain<'_>)]
pub(crate) struct Vm<'file> {
    file: Pin<&'file FileData<'file>>,
    va_size: u64,
}

#[pin_data]
#[derive(ioctl::Domain)]
pub(crate) struct VmDomain<'vm> {
    #[pin]
    pub(crate) channels: ioctl::ObjectTable<Channel<'vm>>,
}

#[ioctl::handlers(driver = NovaDriver, table = vms, handle = vm_id)]
impl<'file> Vm<'file> {
    #[inline]
    pub(crate) fn va_size(&self) -> u64 {
        self.va_size
    }

    #[ioctl::create]
    fn new(file: Pin<&'file FileData<'file>>, req: &uapi::drm_nova_vm_create) -> Result<Self> {
        if req.flags != 0 || req.va_size == 0 || !req.va_size.is_multiple_of(PAGE_SIZE) {
            return Err(EINVAL);
        }

        Ok(Self {
            file,
            va_size: req.va_size,
        })
    }

    #[ioctl::access]
    fn bind(&self, req: &uapi::drm_nova_vm_bind, file: &drm::File<NovaDriver>) -> Result<u32> {
        if req.range == 0
            || !req.addr.is_multiple_of(PAGE_SIZE)
            || !req.offset.is_multiple_of(PAGE_SIZE)
            || !req.range.is_multiple_of(PAGE_SIZE)
        {
            return Err(EINVAL);
        }

        let va_end = req.addr.checked_add(req.range).ok_or(EINVAL)?;
        if va_end > self.va_size {
            return Err(EINVAL);
        }

        let object_end = req.offset.checked_add(req.range).ok_or(EINVAL)?;
        let object = NovaObject::lookup_handle(file, req.handle)?;
        if object_end > object.size().try_into()? {
            return Err(EINVAL);
        }

        self.file.reg_data.api.with(|_api| {
            // The VM borrows the file, which borrows registration data. Its nova-core API stays
            // available throughout this access, including while a concurrent destroy waits.
            // Hardware VM creation and binding still need to be exposed by nova-core.
            Err(EOPNOTSUPP)
        })
    }
}
