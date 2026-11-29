VULKAN_HEADERS ?= /tmp/Vulkan-Headers/include

CFLAGS ?= -O2 -Wall -Wextra
CC ?= gcc

all: libvbridge.so vbridge_reader

libvbridge.so: layer/vbridge_layer.c
	$(CC) $(CFLAGS) -std=gnu11 -Wno-missing-field-initializers -shared -fPIC -fvisibility=hidden \
		-I$(VULKAN_HEADERS) -o $@ $< -lpthread -lrt -lm

vbridge_reader: tools/vbridge_reader.c
	$(CC) $(CFLAGS) -std=gnu11 -Wno-missing-field-initializers -o $@ $< -lpthread -lrt -lm

clean:
	rm -f libvbridge.so vbridge_reader

.PHONY: all clean
