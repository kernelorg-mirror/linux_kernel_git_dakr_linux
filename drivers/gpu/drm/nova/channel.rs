// SPDX-License-Identifier: GPL-2.0

//! Example channels belonging to a VM. Hardware channels are not allocated yet.

use kernel::{
    drm::ioctl,
    prelude::*,
    uapi, //
};

use crate::{
    driver::NovaDriver,
    vm::Vm, //
};

#[derive(ioctl::Type)]
pub(crate) struct Channel<'vm> {
    vm: Pin<&'vm Vm<'vm>>,
}

#[ioctl::handlers(
    driver = NovaDriver,
    table = vms[args.vm_id].channels,
    handle = channel_id,
)]
impl<'vm> Channel<'vm> {
    #[ioctl::create]
    fn new(vm: Pin<&'vm Vm<'vm>>, _req: &uapi::drm_nova_channel_create) -> Result<Self> {
        Ok(Self { vm })
    }

    #[ioctl::access]
    fn info(&self, req: &mut uapi::drm_nova_channel_info) -> Result<u32> {
        req.vm_va_size = self.vm.va_size();
        Ok(0)
    }
}
