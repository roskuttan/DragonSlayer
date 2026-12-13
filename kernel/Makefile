# DragonSlayer's EC module for Linux with Secure Boot on (see dragonslayer_ec.c).
# Normally built and signed by DKMS (release/linux/install.sh). By hand:
#   make            build for the running kernel
#   make clean
obj-m := dragonslayer_ec.o

KDIR ?= /lib/modules/$(shell uname -r)/build

all:
	$(MAKE) -C $(KDIR) M=$(CURDIR) modules

clean:
	$(MAKE) -C $(KDIR) M=$(CURDIR) clean
