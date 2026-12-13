/* SPDX-License-Identifier: GPL-2.0 */
#ifndef _LINUX_MISCDEVICE_H
#define _LINUX_MISCDEVICE_H
#include <linux/major.h>
#include <linux/list.h>
#include <linux/kref.h>
#include <linux/types.h>
#include <linux/device.h>

/*
 *	These allocations are managed by device@lanana.org. If you need
 *	an entry that is not assigned here, it can be moved and
 *	reassigned or dynamically set if a fixed value is not justified.
 */

#define PSMOUSE_MINOR		1
#define MS_BUSMOUSE_MINOR	2	/* unused */
#define ATIXL_BUSMOUSE_MINOR	3	/* unused */
/*#define AMIGAMOUSE_MINOR	4	FIXME OBSOLETE */
#define ATARIMOUSE_MINOR	5	/* unused */
#define SUN_MOUSE_MINOR		6	/* unused */
#define APOLLO_MOUSE_MINOR	7	/* unused */
#define PC110PAD_MINOR		9	/* unused */
/*#define ADB_MOUSE_MINOR	10	FIXME OBSOLETE */
#define WATCHDOG_MINOR		130	/* Watchdog timer     */
#define TEMP_MINOR		131	/* Temperature Sensor */
#define APM_MINOR_DEV		134
#define RTC_MINOR		135
/*#define EFI_RTC_MINOR		136	was EFI Time services */
#define VHCI_MINOR		137
#define SUN_OPENPROM_MINOR	139
#define DMAPI_MINOR		140	/* unused */
#define NVRAM_MINOR		144
#define SBUS_FLASH_MINOR	152
#define SGI_MMTIMER		153
#define PMU_MINOR		154
#define STORE_QUEUE_MINOR	155	/* unused */
#define LCD_MINOR		156
#define AC_MINOR		157
#define BUTTON_MINOR		158	/* Major 10, Minor 158, /dev/nwbutton */
#define NWFLASH_MINOR		160	/* MAJOR is 10 - miscdevice */
#define ENVCTRL_MINOR		162
#define I2O_MINOR		166
#define UCTRL_MINOR		174
#define AGPGART_MINOR		175
#define TOSH_MINOR_DEV		181
#define HWRNG_MINOR		183
/*#define MICROCODE_MINOR	184	unused */
#define KEYPAD_MINOR		185
#define IRNET_MINOR		187
#define D7S_MINOR		193
#define VFIO_MINOR		196
#define PXA3XX_GCU_MINOR	197
#define TUN_MINOR		200
#define CUSE_MINOR		203
#define MPT_MINOR		220
#define MPT2SAS_MINOR		221
#define MPT3SAS_MINOR		222
#define UINPUT_MINOR		223
#define MISC_MCELOG_MINOR	227
#define HPET_MINOR		228
#define FUSE_MINOR		229
#define SNAPSHOT_MINOR		231
#define KVM_MINOR		232
#define BTRFS_MINOR		234
#define AUTOFS_MINOR		235
#define MAPPER_CTRL_MINOR	236
#define LOOP_CTRL_MINOR		237
#define VHOST_NET_MINOR		238
#define UHID_MINOR		239
#define USERIO_MINOR		240
#define VHOST_VSOCK_MINOR	241
#define EISA_EEPROM_MINOR	241
#define RFKILL_MINOR		242

/*
 * Misc char device minor code space division related to below macro:
 *
 * <  255  : Fixed minor code
 * == 255  : Indicator to request dynamic minor code
 * >  255  : Dynamic minor code requested, 1048320 minor codes totally.
 */
#define MISC_DYNAMIC_MINOR	255

struct file;
struct misc_device;
struct misc_ops;

struct miscdevice {
	int minor;
	const char *name;
	const struct file_operations *fops;
	struct list_head list;
	struct device *parent;
	struct device *this_device;
	const struct attribute_group **groups;
	const char *nodename;
	umode_t mode;
	const struct misc_ops *ops;
};

/**
 * struct misc_file - core-owned per-open context for misc_ops
 * @file: Borrowed VFS file, valid during open, ioctl and compat_ioctl.
 *	Always %NULL during close.
 * @driver_priv: Per-open driver data, initialized by open and released by close.
 * @mdev: Core-owned reference to the misc class device.
 *
 * The reference to @mdev does not extend the lifetime of the registration
 * descriptor or its resources. The core owns @file->private_data and @file->f_op;
 * drivers store their per-open data in @driver_priv. Only @driver_priv may be
 * modified by the driver.
 */
struct misc_file {
	struct file *file;
	void *driver_priv;
	struct misc_device *mdev;

	/* private: */
	struct list_head list;
	struct kref kref;
};

/**
 * struct misc_ops - driver callbacks for core-managed misc files
 * @open: Optional callback to initialize per-open driver data. Return zero on
 *	success or a negative errno on failure. A failed open must unwind its own
 *	state; close is not called on failure.
 * @close: Optional callback to release per-open driver data. Called once after
 *	@open succeeds, or if @open is omitted, on final file release or device
 *	deregistration, whichever happens first. The VFS file may already
 *	have been released.
 * @ioctl: Optional callback for native ioctl commands.
 * @compat_ioctl: Optional callback for 32-bit userspace on a 64-bit kernel.
 *	See misc_compat_ptr_ioctl() for compatible pointer arguments.
 *
 * The core returns -ENOTTY for a missing ioctl callback and -ENODEV once
 * access has been revoked.
 *
 * The driver must keep the registration descriptor valid at least until
 * misc_deregister() returns. No driver callbacks run after it returns.
 * Module exit must deregister devices before releasing callback resources;
 * open files do not pin the driver module.
 * Callbacks may run concurrently; drivers must serialize access to shared state.
 * Callbacks must not synchronously deregister their own device or wait for
 * another callback on that device to complete.
 */
struct misc_ops {
	int (*open)(struct miscdevice *reg_desc, struct misc_file *file);
	void (*close)(struct miscdevice *reg_desc, struct misc_file *file);
	long (*ioctl)(struct miscdevice *reg_desc, struct misc_file *file,
		      unsigned int cmd, unsigned long arg);
	long (*compat_ioctl)(struct miscdevice *reg_desc, struct misc_file *file,
			     unsigned int cmd, unsigned long arg);
};

#ifdef CONFIG_COMPAT
long misc_compat_ptr_ioctl(struct miscdevice *misc, struct misc_file *file,
			   unsigned int cmd, unsigned long arg);
#else
#define misc_compat_ptr_ioctl NULL
#endif

extern int misc_register(struct miscdevice *misc);
extern void misc_deregister(struct miscdevice *misc);

/*
 * Helper macro for drivers that don't do anything special in the initcall.
 * This helps to eliminate boilerplate code.
 */
#define builtin_misc_device(__misc_device) \
	builtin_driver(__misc_device, misc_register)

/*
 * Helper macro for drivers that don't do anything special in module init / exit
 * call. This helps to eliminate boilerplate code.
 */
#define module_misc_device(__misc_device) \
	module_driver(__misc_device, misc_register, misc_deregister)

#define MODULE_ALIAS_MISCDEV(minor)				\
	MODULE_ALIAS("char-major-" __stringify(MISC_MAJOR)	\
	"-" __stringify(minor))
#endif
