// SPDX-License-Identifier: GPL-2.0
/*
 * linux/drivers/char/misc.c
 *
 * Generic misc open routine by Johan Myreen
 *
 * Based on code from Linus
 *
 * Teemu Rantanen's Microsoft Busmouse support and Derrick Cole's
 *   changes incorporated into 0.97pl4
 *   by Peter Cervasio (pete%q106fm.uucp@wupost.wustl.edu) (08SEP92)
 *   See busmouse.c for particulars.
 *
 * Made things a lot mode modular - easy to compile in just one or two
 * of the misc drivers, as they are now completely independent. Linus.
 *
 * Support for loadable modules. 8-Sep-95 Philip Blundell <pjb27@cam.ac.uk>
 *
 * Fixed a failing symbol register to free the device registration
 *		Alan Cox <alan@lxorguk.ukuu.org.uk> 21-Jan-96
 *
 * Dynamic minors and /proc/mice by Alessandro Rubini. 26-Mar-96
 *
 * Renamed to misc and miscdevice to be more accurate. Alan Cox 26-Mar-96
 *
 * Handling of mouse minor numbers for kerneld:
 *  Idea by Jacques Gelinas <jack@solucorp.qc.ca>,
 *  adapted by Bjorn Ekwall <bj0rn@blox.se>
 *  corrected by Alan Cox <alan@lxorguk.ukuu.org.uk>
 *
 * Changes for kmod (from kerneld):
 *	Cyrus Durgin <cider@speakeasy.org>
 *
 * Added devfs support. Richard Gooch <rgooch@atnf.csiro.au>  10-Jan-1998
 */

#include <linux/module.h>

#include <linux/compat.h>
#include <linux/fs.h>
#include <linux/errno.h>
#include <linux/miscdevice.h>
#include <linux/kernel.h>
#include <linux/major.h>
#include <linux/mutex.h>
#include <linux/proc_fs.h>
#include <linux/seq_file.h>
#include <linux/stat.h>
#include <linux/init.h>
#include <linux/device.h>
#include <linux/tty.h>
#include <linux/kmod.h>
#include <linux/gfp.h>
#include <linux/slab.h>
#include <linux/revocable.h>

/*
 * Core-owned class device. The driver owns the registration descriptor and
 * keeps it valid until misc_deregister() returns. References to dev may keep
 * this object alive beyond that point, but do not keep registration alive.
 */
struct misc_device {
	struct device dev;
	struct miscdevice *reg_desc;
	struct revocable revocable;
	struct {
		struct list_head list;
		struct mutex lock;
	} files;
};

/*
 * Head entry for the doubly linked miscdevice list
 */
static LIST_HEAD(misc_list);
static DEFINE_MUTEX(misc_mtx);

/*
 * Assigned numbers.
 */
static DEFINE_IDA(misc_minors_ida);

static int misc_minor_alloc(int minor)
{
	int ret = 0;

	if (minor == MISC_DYNAMIC_MINOR) {
		/* allocate free id */
		ret = ida_alloc_range(&misc_minors_ida, MISC_DYNAMIC_MINOR + 1,
				      MINORMASK, GFP_KERNEL);
	} else {
		ret = ida_alloc_range(&misc_minors_ida, minor, minor, GFP_KERNEL);
	}
	return ret;
}

static void misc_minor_free_and_reset(struct miscdevice *misc)
{
	ida_free(&misc_minors_ida, misc->minor);
	if (misc->minor > MISC_DYNAMIC_MINOR)
		misc->minor = MISC_DYNAMIC_MINOR;
}

#ifdef CONFIG_PROC_FS
static void *misc_seq_start(struct seq_file *seq, loff_t *pos)
{
	mutex_lock(&misc_mtx);
	return seq_list_start(&misc_list, *pos);
}

static void *misc_seq_next(struct seq_file *seq, void *v, loff_t *pos)
{
	return seq_list_next(v, &misc_list, pos);
}

static void misc_seq_stop(struct seq_file *seq, void *v)
{
	mutex_unlock(&misc_mtx);
}

static int misc_seq_show(struct seq_file *seq, void *v)
{
	const struct miscdevice *p = list_entry(v, struct miscdevice, list);

	seq_printf(seq, "%3i %s", p->minor, p->name ? p->name : "");
	if (p->id.present)
		seq_printf(seq, "%u", p->id.value);
	seq_putc(seq, '\n');
	return 0;
}


static const struct seq_operations misc_seq_ops = {
	.start = misc_seq_start,
	.next  = misc_seq_next,
	.stop  = misc_seq_stop,
	.show  = misc_seq_show,
};
#endif

static void misc_file_init(struct misc_file *mfile, struct misc_device *mdev,
			   struct file *file)
{
	mfile->file = file;
	mfile->mdev = mdev;
	INIT_LIST_HEAD(&mfile->list);
	kref_init(&mfile->kref);
}

static void misc_file_get(struct misc_file *file)
{
	kref_get(&file->kref);
}

static void misc_file_release(struct kref *kref)
{
	struct misc_file *file = container_of(kref, struct misc_file, kref);

	put_device(&file->mdev->dev);
	kfree(file);
}

static void misc_file_put(struct misc_file *file)
{
	kref_put(&file->kref, misc_file_release);
}

static void misc_file_close(struct miscdevice *misc, struct misc_file *file)
{
	file->file = NULL;

	if (misc->ops->close)
		misc->ops->close(misc, file);

	file->driver_priv = NULL;
}

static int misc_release(struct inode *inode, struct file *file)
{
	struct misc_file *mfile = file->private_data;
	struct misc_device *mdev = mfile->mdev;
	struct miscdevice *misc;

	revocable_try_access_or_skip_scoped(&mdev->revocable, misc) {
		scoped_guard(mutex, &mdev->files.lock)
			list_del_init(&mfile->list);

		misc_file_close(misc, mfile);
		misc_file_put(mfile);
	}

	file->private_data = NULL;
	misc_file_put(mfile);

	return 0;
}

static ssize_t misc_read_iter(struct kiocb *iocb, struct iov_iter *to)
{
	struct misc_file *mfile = iocb->ki_filp->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return(&mfile->mdev->revocable, misc);
	if (!misc->ops->read_iter)
		return -EINVAL;

	return misc->ops->read_iter(misc, mfile, iocb, to);
}

static ssize_t misc_write_iter(struct kiocb *iocb, struct iov_iter *from)
{
	struct misc_file *mfile = iocb->ki_filp->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return(&mfile->mdev->revocable, misc);
	if (!misc->ops->write_iter)
		return -EINVAL;

	return misc->ops->write_iter(misc, mfile, iocb, from);
}

static long misc_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct misc_file *mfile = file->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return(&mfile->mdev->revocable, misc);
	if (!misc->ops->ioctl)
		return -ENOTTY;

	return misc->ops->ioctl(misc, mfile, cmd, arg);
}

#ifdef CONFIG_COMPAT
/**
 * misc_compat_ptr_ioctl - forward a compat ioctl to the native ioctl callback
 * @misc: registration descriptor
 * @file: per-open file context
 * @cmd: ioctl command
 * @arg: userspace argument
 *
 * Set &struct misc_ops.compat_ioctl to this helper if the command numbers
 * match for 32-bit and 64-bit userspace and all commands either ignore
 * @arg or take a pointer to a type with the same layout in both ABIs.
 *
 * Return: The result of the native ioctl callback or -ENOIOCTLCMD if absent.
 */
long misc_compat_ptr_ioctl(struct miscdevice *misc, struct misc_file *file,
			   unsigned int cmd, unsigned long arg)
{
	if (!misc->ops->ioctl)
		return -ENOIOCTLCMD;

	return misc->ops->ioctl(misc, file, cmd, (unsigned long)compat_ptr(arg));
}
EXPORT_SYMBOL(misc_compat_ptr_ioctl);

static long misc_compat_ioctl(struct file *file, unsigned int cmd, unsigned long arg)
{
	struct misc_file *mfile = file->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return(&mfile->mdev->revocable, misc);
	if (!misc->ops->compat_ioctl)
		return -ENOTTY;

	return misc->ops->compat_ioctl(misc, mfile, cmd, arg);
}
#endif

static int misc_mmap(struct file *file, struct vm_area_struct *vma)
{
	struct misc_file *mfile = file->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return(&mfile->mdev->revocable, misc);
	if (!misc->ops->mmap)
		return -ENODEV;

	return misc->ops->mmap(misc, mfile, vma);
}

static void misc_show_fdinfo(struct seq_file *m, struct file *file)
{
	struct misc_file *mfile = file->private_data;
	struct miscdevice *misc;

	revocable_try_access_or_return_void(&mfile->mdev->revocable, misc);
	if (misc->ops->show_fdinfo)
		misc->ops->show_fdinfo(misc, mfile, m);
}

static const struct file_operations misc_file_fops = {
	.owner		= THIS_MODULE,
	.release	= misc_release,
	.read_iter	= misc_read_iter,
	.write_iter	= misc_write_iter,
	.unlocked_ioctl	= misc_ioctl,
#ifdef CONFIG_COMPAT
	.compat_ioctl	= misc_compat_ioctl,
#endif
	.mmap		= misc_mmap,
	.show_fdinfo	= misc_show_fdinfo,
};

static int __misc_open_legacy(struct inode *inode, struct file *file,
			      struct miscdevice *misc,
			      const struct file_operations *fops)
{
	lockdep_assert_held(&misc_mtx);

	file->private_data = misc;
	replace_fops(file, fops);
	return file->f_op->open ? file->f_op->open(inode, file) : 0;
}

static int __misc_open(struct misc_device *mdev, struct file *file)
{
	struct miscdevice *misc;
	struct misc_file *mfile;
	int ret = -ENODEV;

	mfile = kzalloc_obj(*mfile, GFP_KERNEL_ACCOUNT);
	if (!mfile) {
		put_device(&mdev->dev);
		return -ENOMEM;
	}

	/* mfile takes ownership of the device reference acquired by misc_try_open(). */
	misc_file_init(mfile, mdev, file);

	revocable_try_access_or_skip_scoped(&mdev->revocable, misc) {
		file->private_data = mfile;
		replace_fops(file, fops_get(&misc_file_fops));

		ret = misc->ops->open ? misc->ops->open(misc, mfile) : 0;
		if (!ret) {
			guard(mutex)(&mdev->files.lock);

			misc_file_get(mfile);
			list_add_tail(&mfile->list, &mdev->files.list);
			return 0;
		}
	}

	/* VFS does not call release when open fails. */
	file->private_data = NULL;
	misc_file_put(mfile);

	return ret;
}

static struct miscdevice *misc_find_device(int minor)
{
	struct miscdevice *misc;

	lockdep_assert_held(&misc_mtx);

	list_for_each_entry(misc, &misc_list, list) {
		if (misc->minor == minor)
			return misc;
	}
	return NULL;
}

/* Return 1 if no interface was acquired, 0 on success, or a negative errno. */
static int misc_try_open(struct inode *inode, struct file *file)
{
	struct misc_device *mdev;

	scoped_guard(mutex, &misc_mtx) {
		struct miscdevice *misc = misc_find_device(iminor(inode));

		if (!misc)
			return 1;

		if (!misc->ops) {
			const struct file_operations *fops = fops_get(misc->fops);

			if (!fops)
				return 1;

			return __misc_open_legacy(inode, file, misc, fops);
		}
		mdev = container_of(misc->this_device, struct misc_device, dev);

		/*
		 * Keep mdev and its revocable state alive after dropping misc_mtx.
		 * __misc_open() transfers this reference to the file on success
		 * or drops it on failure.
		 */
		get_device(&mdev->dev);
	}

	return __misc_open(mdev, file);
}

static int misc_open(struct inode *inode, struct file *file)
{
	int minor = iminor(inode);
	int ret;

	ret = misc_try_open(inode, file);
	if (ret != 1)
		return ret;

	/* Only fixed minors have module aliases before registration. */
	if (minor < MISC_DYNAMIC_MINOR) {
		request_module("char-major-%d-%d", MISC_MAJOR, minor);

		ret = misc_try_open(inode, file);
		if (ret != 1)
			return ret;
	}

	return -ENODEV;
}

static char *misc_devnode(const struct device *dev, umode_t *mode)
{
	const struct misc_device *mdev = container_of_const(dev, struct misc_device, dev);
	const struct miscdevice *c = mdev->reg_desc;

	if (mode && c->mode)
		*mode = c->mode;
	if (c->nodename)
		return kstrdup(c->nodename, GFP_KERNEL);
	return NULL;
}

static const struct class misc_class = {
	.name		= "misc",
	.devnode	= misc_devnode,
};

static void misc_device_release_legacy(struct device *dev)
{
	struct misc_device *mdev = container_of(dev, struct misc_device, dev);

	kfree(mdev);
}

static void misc_device_release(struct device *dev)
{
	struct misc_device *mdev = container_of(dev, struct misc_device, dev);

	revocable_destroy(&mdev->revocable);
	mutex_destroy(&mdev->files.lock);
	kfree(mdev);
}

static struct device *misc_device_create(struct miscdevice *misc)
{
	struct misc_device *mdev;
	int err;

	mdev = kzalloc_obj(*mdev);
	if (!mdev)
		return ERR_PTR(-ENOMEM);

	if (misc->ops) {
		err = revocable_init(&mdev->revocable, misc);
		if (err) {
			kfree(mdev);
			return ERR_PTR(err);
		}
		mutex_init(&mdev->files.lock);
		INIT_LIST_HEAD(&mdev->files.list);
	}

	mdev->reg_desc = misc;
	device_initialize(&mdev->dev);
	mdev->dev.devt = MKDEV(MISC_MAJOR, misc->minor);
	mdev->dev.class = &misc_class;
	mdev->dev.parent = misc->parent;
	mdev->dev.groups = misc->groups;
	mdev->dev.release = misc->ops ? misc_device_release : misc_device_release_legacy;
	dev_set_drvdata(&mdev->dev, misc);

	if (misc->id.present)
		err = dev_set_name(&mdev->dev, "%s%u", misc->name, misc->id.value);
	else
		err = dev_set_name(&mdev->dev, "%s", misc->name);
	if (err)
		goto err_put_device;

	err = device_add(&mdev->dev);
	if (err)
		goto err_put_device;

	return &mdev->dev;

err_put_device:
	put_device(&mdev->dev);
	return ERR_PTR(err);
}

static const struct file_operations misc_fops = {
	.owner		= THIS_MODULE,
	.open		= misc_open,
	.llseek		= noop_llseek,
};

/**
 *	misc_register	-	register a miscellaneous device
 *	@misc: device structure
 *
 *	Register a miscellaneous device with the kernel. If the minor
 *	number is set to %MISC_DYNAMIC_MINOR a minor number is assigned
 *	and placed in the minor field of the structure. For other cases
 *	the minor number requested is used.
 *
 *	The caller owns @misc, which is linked into the kernel and must
 *	remain valid until misc_deregister() returns. The associated class
 *	device is owned by misc core and may outlive the registration if
 *	other references to it remain. Such references do not extend the
 *	lifetime of @misc or the driver's resources.
 *
 *	Drivers may supply either ops or fops, but not both. With ops, the
 *	core owns file->private_data and passes a struct misc_file to the
 *	driver callbacks. With fops, file->private_data initially points to
 *	@misc and the driver may replace it. A device with neither interface
 *	may still be registered for its sysfs attributes.
 *
 *	Return: 0 on success or a negative errno on failure.
 */
int misc_register(struct miscdevice *misc)
{
	int err = 0;

	if (misc->ops && misc->fops)
		return -EINVAL;

	if (misc->minor > MISC_DYNAMIC_MINOR) {
		pr_err("Invalid fixed minor %d for miscdevice '%s'\n",
		       misc->minor, misc->name);
		return -EINVAL;
	}

	INIT_LIST_HEAD(&misc->list);

	mutex_lock(&misc_mtx);

	if (misc->minor == MISC_DYNAMIC_MINOR) {
		int i = misc_minor_alloc(misc->minor);

		if (i < 0) {
			err = -EBUSY;
			goto out;
		}
		misc->minor = i;
	} else {
		int i;

		if (misc_find_device(misc->minor)) {
			err = -EBUSY;
			goto out;
		}

		i = misc_minor_alloc(misc->minor);
		if (i < 0) {
			err = -EBUSY;
			goto out;
		}
	}

	misc->this_device = misc_device_create(misc);
	if (IS_ERR(misc->this_device)) {
		misc_minor_free_and_reset(misc);
		err = PTR_ERR(misc->this_device);
		goto out;
	}

	/*
	 * Add it to the front, so that later devices can "override"
	 * earlier defaults
	 */
	list_add(&misc->list, &misc_list);
 out:
	mutex_unlock(&misc_mtx);
	return err;
}
EXPORT_SYMBOL(misc_register);

static void misc_device_revoke(struct misc_device *mdev)
{
	struct miscdevice *misc = mdev->reg_desc;
	struct misc_file *mfile, *next;

	revocable_revoke(&mdev->revocable);

	/* Revocation drained all opens and releases that can modify the list. */
	list_for_each_entry_safe(mfile, next, &mdev->files.list, list) {
		list_del_init(&mfile->list);
		misc_file_close(misc, mfile);
		misc_file_put(mfile);
	}
}

/**
 *	misc_deregister - unregister a miscellaneous device
 *	@misc: device to unregister
 *
 *	Unregister a miscellaneous device that was previously
 *	successfully registered with misc_register().
 *
 *	For devices using ops, stop new callback entry, wait for callbacks
 *	already running, and close remaining file contexts before returning.
 *	Open file descriptions may outlive the registration; their final
 *	release then only frees core-owned state. Drivers must keep resources
 *	used by callbacks valid until this function returns.
 *
 *	Mappings established by mmap() can outlive the registration.
 *	misc_deregister() neither invalidates them nor synchronizes VMA
 *	callbacks. Drivers must keep mapped resources valid for the lifetime
 *	of the mappings or revoke access before releasing those resources.
 */
void misc_deregister(struct miscdevice *misc)
{
	struct misc_device *mdev = container_of(misc->this_device,
						struct misc_device,
						dev);

	scoped_guard(mutex, &misc_mtx) {
		list_del_init(&misc->list);

		/* Keep legacy teardown under misc_mtx. */
		if (!misc->ops) {
			device_unregister(misc->this_device);
			misc_minor_free_and_reset(misc);
			return;
		}
	}
	misc_device_revoke(mdev);

	device_del(&mdev->dev);
	mdev->reg_desc = NULL;
	dev_set_drvdata(&mdev->dev, NULL);
	put_device(&mdev->dev);

	misc_minor_free_and_reset(misc);
}
EXPORT_SYMBOL(misc_deregister);

static int __init misc_init(void)
{
	int err;
	struct proc_dir_entry *misc_proc_file;

	misc_proc_file = proc_create_seq("misc", 0, NULL, &misc_seq_ops);
	err = class_register(&misc_class);
	if (err)
		goto fail_remove;

	err = __register_chrdev(MISC_MAJOR, 0, MINORMASK + 1, "misc", &misc_fops);
	if (err < 0)
		goto fail_printk;
	return 0;

fail_printk:
	pr_err("unable to get major %d for misc devices\n", MISC_MAJOR);
	class_unregister(&misc_class);
fail_remove:
	if (misc_proc_file)
		remove_proc_entry("misc", NULL);
	return err;
}
subsys_initcall(misc_init);
