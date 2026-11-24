/* SPDX-License-Identifier: MIT */

#ifndef __NOVA_DRM_UNSTABLE_H__
#define __NOVA_DRM_UNSTABLE_H__

#include <drm/drm.h>

/* DISCLAIMER: Do not use, this is not a stable uAPI.
 *
 * This uAPI serves only testing purposes as long as this driver is still in
 * development. It is required to implement and test infrastructure which is
 * upstreamed in the context of this driver. See also [1].
 *
 * The uAPI in this file may change incompatibly. Stable interfaces should
 * be moved to include/uapi/drm/nova_drm.h.
 *
 * [1] https://lore.kernel.org/dri-devel/Zfsj0_tb-0-tNrJy@cassiopeiae/
 */

#if defined(__cplusplus)
extern "C" {
#endif

/**
 * enum drm_nova_architecture - GPU architecture identifier
 */
enum drm_nova_architecture {
	NOVA_DRM_ARCHITECTURE_TURING		= 0x16,
	NOVA_DRM_ARCHITECTURE_AMPERE		= 0x17,
	NOVA_DRM_ARCHITECTURE_HOPPER		= 0x18,
	NOVA_DRM_ARCHITECTURE_ADA		= 0x19,
	NOVA_DRM_ARCHITECTURE_BLACKWELL_GB10X	= 0x1a,
	NOVA_DRM_ARCHITECTURE_BLACKWELL_GB20X	= 0x1b,
};

/**
 * enum drm_nova_chipid - opaque GPU chip identifier
 *
 * These values identify the chip a GPU is based on. They are otherwise
 * opaque: userspace must not assume the values carry any particular meaning
 * or encoding, only that they may be compared against this enum.
 */
enum drm_nova_chipid {
	/* Turing */
	NOVA_DRM_CHIPID_TU102			= 0x162,
	NOVA_DRM_CHIPID_TU104			= 0x164,
	NOVA_DRM_CHIPID_TU106			= 0x166,
	NOVA_DRM_CHIPID_TU117			= 0x167,
	NOVA_DRM_CHIPID_TU116			= 0x168,
	/* Ampere */
	NOVA_DRM_CHIPID_GA100			= 0x170,
	NOVA_DRM_CHIPID_GA102			= 0x172,
	NOVA_DRM_CHIPID_GA103			= 0x173,
	NOVA_DRM_CHIPID_GA104			= 0x174,
	NOVA_DRM_CHIPID_GA106			= 0x176,
	NOVA_DRM_CHIPID_GA107			= 0x177,
	/* Hopper */
	NOVA_DRM_CHIPID_GH100			= 0x180,
	/* Ada */
	NOVA_DRM_CHIPID_AD102			= 0x192,
	NOVA_DRM_CHIPID_AD103			= 0x193,
	NOVA_DRM_CHIPID_AD104			= 0x194,
	NOVA_DRM_CHIPID_AD106			= 0x196,
	NOVA_DRM_CHIPID_AD107			= 0x197,
	/* Blackwell GB10x */
	NOVA_DRM_CHIPID_GB100			= 0x1a0,
	NOVA_DRM_CHIPID_GB102			= 0x1a2,
	/* Blackwell GB20x */
	NOVA_DRM_CHIPID_GB202			= 0x1b2,
	NOVA_DRM_CHIPID_GB203			= 0x1b3,
	NOVA_DRM_CHIPID_GB205			= 0x1b5,
	NOVA_DRM_CHIPID_GB206			= 0x1b6,
	NOVA_DRM_CHIPID_GB207			= 0x1b7,
};

/**
 * struct drm_nova_gem_create - create a new DRM GEM object
 */
struct drm_nova_gem_create {
	/**
	 * @handle: The handle of the new DRM GEM object.
	 */
	__u32 handle;

	/**
	 * @pad: 32 bit padding, should be 0.
	 */
	__u32 pad;

	/**
	 * @size: The size of the new DRM GEM object.
	 */
	__u64 size;
};

/**
 * struct drm_nova_gem_info - query DRM GEM object metadata
 */
struct drm_nova_gem_info {
	/**
	 * @handle: The handle of the DRM GEM object to query.
	 */
	__u32 handle;

	/**
	 * @pad: 32 bit padding, should be 0.
	 */
	__u32 pad;

	/**
	 * @size: The size of the DRM GEM object.
	 */
	__u64 size;
};

/**
 * struct drm_nova_info - query device information
 */
struct drm_nova_info {
	/**
	 * @id: The identifier of the information to query.
	 */
	__u32 id;

	/**
	 * @size: The amount of space allocated by userspace at @data. The kernel
	 * will return the number of bytes it wrote, or the size of the queried
	 * information structure if @data is NULL.
	 */
	__u32 size;

	/**
	 * @data: Pointer to the userspace buffer into which the queried
	 * information will be written. May be NULL, in which case nothing is
	 * written and @size is set to the size of the information structure so
	 * userspace can allocate a suitably sized buffer.
	 */
	__u64 data;
};

/**
 * DRM_NOVA_INFO_GPU
 *
 * Query GPU information. The result is returned in a
 * &struct drm_nova_info_gpu.
 */
#define DRM_NOVA_INFO_GPU		0x00

/**
 * struct drm_nova_info_gpu - GPU information
 */
struct drm_nova_info_gpu {
	/**
	 * @architecture: GPU architecture identifier.
	 *
	 * See &enum drm_nova_architecture for currently known architectures.
	 */
	__u32 architecture;

	/**
	 * @chipid: Opaque GPU chip identifier.
	 *
	 * See &enum drm_nova_chipid for currently known chips.
	 */
	__u32 chipid;

	/**
	 * @vram_size: Amount of usable FB, excluding GSP carveouts and protected
	 * regions.
	 */
	__u64 vram_size;

	/**
	 * @vram_bar_size: Size of the PCI BAR aperture used to access VRAM, in bytes.
	 */
	__u64 vram_bar_size;

	/**
	 * @gpu_name: NUL-terminated full GPU name.
	 */
	__u8 gpu_name[64];

	/**
	 * @gpu_short_name: NUL-terminated short GPU name.
	 */
	__u8 gpu_short_name[64];

	/**
	 * @gpu_gid: 16-byte SHA-1 GPU identifier supplied by GSP-RM.
	 */
	__u8 gpu_gid[16];
};

/**
 * struct drm_nova_vm_create - create a scoped software VM
 *
 * This lifetime example does not allocate hardware page tables. The VM is
 * destroyed by VM_DESTROY, file close, or device removal.
 */
struct drm_nova_vm_create {
	/** @vm_id: The new VM identifier, scoped to this file. */
	__u32 vm_id;

	/** @flags: Reserved, must be zero. */
	__u32 flags;

	/**
	 * @va_size: Size of the address space starting at zero, in bytes.
	 * Must be a nonzero multiple of 4096.
	 */
	__u64 va_size;
};

/**
 * struct drm_nova_vm_destroy - destroy a scoped software VM
 *
 * All channels belonging to the VM are destroyed first.
 */
struct drm_nova_vm_destroy {
	/** @vm_id: The identifier returned by VM_CREATE. */
	__u32 vm_id;
};

/**
 * struct drm_nova_vm_bind - validate a GEM mapping request for a VM
 *
 * Hardware mapping is not implemented. Valid requests return EOPNOTSUPP
 * without installing a mapping.
 */
struct drm_nova_vm_bind {
	/** @vm_id: The identifier returned by VM_CREATE. */
	__u32 vm_id;

	/** @handle: GEM object handle belonging to this file. */
	__u32 handle;

	/** @addr: Start address in the VM, aligned to 4096 bytes. */
	__u64 addr;

	/** @offset: Offset into the GEM object, aligned to 4096 bytes. */
	__u64 offset;

	/**
	 * @range: Nonzero mapping size, aligned to 4096 bytes.
	 * The address range must fit in the VM and the object range must fit
	 * in the GEM object.
	 */
	__u64 range;
};

/**
 * struct drm_nova_channel_create - create a scoped software channel in a VM
 *
 * This lifetime example does not allocate a hardware channel. The channel is
 * destroyed by CHANNEL_DESTROY or when its parent VM is destroyed, including
 * on file close or device removal.
 */
struct drm_nova_channel_create {
	/** @vm_id: The parent VM identifier returned by VM_CREATE. */
	__u32 vm_id;

	/** @channel_id: The new channel identifier, scoped to this VM. */
	__u32 channel_id;
};

/**
 * struct drm_nova_channel_destroy - destroy a scoped software channel
 */
struct drm_nova_channel_destroy {
	/** @vm_id: The parent VM identifier returned by VM_CREATE. */
	__u32 vm_id;

	/** @channel_id: The identifier returned by CHANNEL_CREATE for this VM. */
	__u32 channel_id;
};

/**
 * struct drm_nova_channel_info - query a scoped software channel
 */
struct drm_nova_channel_info {
	/** @vm_id: The parent VM identifier returned by VM_CREATE. */
	__u32 vm_id;

	/** @channel_id: The identifier returned by CHANNEL_CREATE for this VM. */
	__u32 channel_id;

	/** @vm_va_size: Returns the parent VM's address-space size, in bytes. */
	__u64 vm_va_size;
};

#define DRM_NOVA_INFO			0x00
#define DRM_NOVA_GEM_CREATE		0x01
#define DRM_NOVA_GEM_INFO		0x02
#define DRM_NOVA_VM_CREATE		0x03
#define DRM_NOVA_VM_DESTROY		0x04
#define DRM_NOVA_VM_BIND			0x05
#define DRM_NOVA_CHANNEL_CREATE		0x06
#define DRM_NOVA_CHANNEL_DESTROY		0x07
#define DRM_NOVA_CHANNEL_INFO		0x08

/* Note: this is an enum so that it can be resolved by Rust bindgen. */
enum {
	DRM_IOCTL_NOVA_INFO		= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_INFO,
						   struct drm_nova_info),
	DRM_IOCTL_NOVA_GEM_CREATE	= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_GEM_CREATE,
						   struct drm_nova_gem_create),
	DRM_IOCTL_NOVA_GEM_INFO		= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_GEM_INFO,
						   struct drm_nova_gem_info),
	DRM_IOCTL_NOVA_VM_CREATE		= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_VM_CREATE,
						   struct drm_nova_vm_create),
	DRM_IOCTL_NOVA_VM_DESTROY	= DRM_IOW(DRM_COMMAND_BASE + DRM_NOVA_VM_DESTROY,
						  struct drm_nova_vm_destroy),
	DRM_IOCTL_NOVA_VM_BIND		= DRM_IOW(DRM_COMMAND_BASE + DRM_NOVA_VM_BIND,
						  struct drm_nova_vm_bind),
	DRM_IOCTL_NOVA_CHANNEL_CREATE	= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_CHANNEL_CREATE,
						   struct drm_nova_channel_create),
	DRM_IOCTL_NOVA_CHANNEL_DESTROY	= DRM_IOW(DRM_COMMAND_BASE + DRM_NOVA_CHANNEL_DESTROY,
						  struct drm_nova_channel_destroy),
	DRM_IOCTL_NOVA_CHANNEL_INFO	= DRM_IOWR(DRM_COMMAND_BASE + DRM_NOVA_CHANNEL_INFO,
						   struct drm_nova_channel_info),
};

#if defined(__cplusplus)
}
#endif

#endif /* __NOVA_DRM_UNSTABLE_H__ */
