// SPDX-License-Identifier: GPL-2.0

#include <linux/miscdevice.h>

__rust_helper void rust_helper_miscdevice_set_id(struct miscdevice *misc, u32 id)
{
	miscdevice_set_id(misc, id);
}
