// SPDX-License-Identifier: GPL-2.0 OR MIT
/*
 * dragonslayer_ec: DragonSlayer's way to the embedded controller (EC) of
 * the MSI GF63 Thin on Linux with Secure Boot on.
 *
 * A locked-down kernel (Secure Boot) refuses the usual routes to the EC
 * (ec_sys write support, /dev/port, ioperm), but a module signed with the
 * machine's own key (MOK) may load, the way signed drivers do on Windows.
 * This one makes a root-only device, /dev/dragonslayer_ec, 256 bytes long
 * like the EC's register space:
 *
 *  - reads: any register, through the kernel's own ACPI EC driver
 *    (ec_read: its lock and handshake), so nothing races the kernel's own
 *    EC traffic;
 *  - writes: only the registers DragonSlayer itself changes, only with
 *    values it would write, and only on EC firmware it was verified on.
 *    Everything else is refused, so the module opens no more than the app
 *    needs, even to root.
 *
 * The rules mirror src/ec/map.rs and src/controller.rs; the app's helper
 * checks every write again before it gets here.
 */

#include <linux/acpi.h>
#include <linux/fs.h>
#include <linux/miscdevice.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/string.h>
#include <linux/uaccess.h>

#define EC_SIZE 256

/* ASCII firmware version (as msi-ec reads it) */
#define FW_ADDR 0xA0
#define FW_LEN 12

/* the registers DragonSlayer may write (src/ec/map.rs) */
#define COOLER_BOOST 0x98 /* bit 7 only */
#define WEBCAM 0x2E	  /* bit 1 only */
#define FAN_MODE 0xF4
#define CHARGE_LIMIT 0xEF
#define KBD_BACKLIGHT 0xF3
#define CPU_CURVE 0x72
#define GPU_CURVE 0x8A
#define CURVE_POINTS 7

/*
 * The verified firmware families (MODELS in src/ec/map.rs), with the lowest
 * speed (%) per curve point: the two hottest never below MSI's own.
 */
struct model {
	const char *fw;
	u8 curve_floor[CURVE_POINTS];
};

static const struct model models[] = {
	{ "16R5EMS1.1", { 20, 20, 20, 20, 20, 70, 85 } }, /* GF63 Thin 10UC */
	{ "16R1EMS1.1", { 20, 20, 20, 20, 20, 55, 62 } }, /* GF63 8RC / 8RD */
};

/* this laptop's; NULL: not verified, no writes */
static const struct model *model;
static char firmware[FW_LEN + 1];
/* one write (check + write) at a time */
static DEFINE_MUTEX(write_lock);

static int curve_index(unsigned int addr)
{
	if (addr >= CPU_CURVE && addr < CPU_CURVE + CURVE_POINTS)
		return addr - CPU_CURVE;
	if (addr >= GPU_CURVE && addr < GPU_CURVE + CURVE_POINTS)
		return addr - GPU_CURVE;
	return -1;
}

/*
 * May DragonSlayer write `*val` to `addr`? 0 if so, else a negative errno.
 * For the one-bit settings only that bit is taken from `*val`: the other
 * bits are the EC's own and are kept as the EC has them right now.
 */
static int check_write(unsigned int addr, u8 *val)
{
	int i = curve_index(addr);
	u8 cur, mask;
	int ret;

	if (i >= 0)
		return (*val >= model->curve_floor[i] && *val <= 100) ? 0 : -EINVAL;

	switch (addr) {
	case FAN_MODE: /* Auto, Silent, Basic, Advanced */
		return (*val == 0x0D || *val == 0x1D || *val == 0x4D || *val == 0x8D) ? 0 : -EINVAL;
	case CHARGE_LIMIT: /* bit 7 + stop at 10..100 % */
		return ((*val & 0x80) && (*val & 0x7F) >= 10 && (*val & 0x7F) <= 100) ? 0 : -EINVAL;
	case KBD_BACKLIGHT: /* 0x80 + level 0..3 */
		return (*val >= 0x80 && *val <= 0x83) ? 0 : -EINVAL;
	case COOLER_BOOST:
	case WEBCAM:
		mask = addr == COOLER_BOOST ? 0x80 : 0x02;
		ret = ec_read(addr, &cur);
		if (ret)
			return ret;
		*val = (cur & ~mask) | (*val & mask);
		return 0;
	default:
		return -EACCES;
	}
}

static ssize_t ds_read(struct file *file, char __user *buf, size_t count, loff_t *ppos)
{
	u8 data[EC_SIZE];
	loff_t pos = *ppos;
	size_t n, i;
	int ret;

	if (pos < 0)
		return -EINVAL;
	if (pos >= EC_SIZE || !count)
		return 0;
	n = min_t(size_t, count, EC_SIZE - pos);
	for (i = 0; i < n; i++) {
		ret = ec_read(pos + i, &data[i]);
		if (ret)
			return ret;
	}
	if (copy_to_user(buf, data, n))
		return -EFAULT;
	*ppos = pos + n;
	return n;
}

static ssize_t ds_write(struct file *file, const char __user *buf, size_t count, loff_t *ppos)
{
	u8 data[EC_SIZE];
	loff_t pos = *ppos;
	size_t i;
	int ret = 0;

	if (!model)
		return -EPERM;
	if (pos < 0 || pos >= EC_SIZE || count > EC_SIZE - pos)
		return -EINVAL;
	if (!count)
		return 0;
	if (copy_from_user(data, buf, count))
		return -EFAULT;

	mutex_lock(&write_lock);
	/* every byte must pass before any is written */
	for (i = 0; i < count; i++) {
		ret = check_write(pos + i, &data[i]);
		if (ret) {
			pr_warn_ratelimited("dragonslayer_ec: refused 0x%02x -> EC 0x%02llx (%d)\n",
					    data[i], (unsigned long long)(pos + i), ret);
			goto out;
		}
	}
	for (i = 0; i < count; i++) {
		ret = ec_write(pos + i, data[i]);
		if (ret)
			goto out;
	}
	*ppos = pos + count;
	ret = count;
out:
	mutex_unlock(&write_lock);
	return ret;
}

static loff_t ds_llseek(struct file *file, loff_t offset, int whence)
{
	return fixed_size_llseek(file, offset, whence, EC_SIZE);
}

static const struct file_operations ds_fops = {
	.owner = THIS_MODULE,
	.read = ds_read,
	.write = ds_write,
	.llseek = ds_llseek,
};

static struct miscdevice ds_dev = {
	.minor = MISC_DYNAMIC_MINOR,
	.name = "dragonslayer_ec",
	.fops = &ds_fops,
	.mode = 0600, /* root only: the app reaches it through its helper */
};

static int __init ds_init(void)
{
	size_t i;
	u8 b;
	int ret;

	for (i = 0; i < FW_LEN; i++) {
		ret = ec_read(FW_ADDR + i, &b);
		if (ret) {
			pr_err("dragonslayer_ec: no embedded controller (%d)\n", ret);
			return -ENODEV;
		}
		firmware[i] = (b >= 0x20 && b < 0x7F) ? b : '\0';
	}
	firmware[FW_LEN] = '\0';
	for (i = 0; i < ARRAY_SIZE(models); i++)
		if (!strncmp(firmware, models[i].fw, strlen(models[i].fw)))
			model = &models[i];

	ret = misc_register(&ds_dev);
	if (ret)
		return ret;
	pr_info("dragonslayer_ec: EC firmware '%s': %s\n", firmware,
		model ? "verified, DragonSlayer's settings writable" : "not verified, read-only");
	return 0;
}

static void __exit ds_exit(void)
{
	misc_deregister(&ds_dev);
}

module_init(ds_init);
module_exit(ds_exit);

MODULE_DESCRIPTION("DragonSlayer: checked access to the MSI GF63 Thin embedded controller");
MODULE_LICENSE("Dual MIT/GPL");
