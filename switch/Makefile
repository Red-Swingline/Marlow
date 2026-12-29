# Runs inside the devkitPro image; use ../build-switch.sh.
include $(DEVKITPRO)/libnx/switch_rules

OUT    := ../marlow
RUST   := ../target/aarch64-unknown-none/release/libmarlow_ffi.a
PKG    := $(DEVKITPRO)/portlibs/switch/bin/aarch64-none-elf-pkg-config
ARCH   := -march=armv8-a+crc+crypto -mtune=cortex-a57 -mtp=soft -fPIE
CFLAGS := -O2 -Wall -Wextra -ffunction-sections $(ARCH) -D__SWITCH__ -I$(DEVKITPRO)/libnx/include -I$(DEVKITPRO)/portlibs/switch/include
LIBS   := $(shell $(PKG) --static --libs sdl2 libcurl) -L$(DEVKITPRO)/libnx/lib -lnx -lm

all: $(OUT).nro

build/main.o: source/main.c Makefile
	@mkdir -p build
	$(CC) $(CFLAGS) -c $< -o $@

$(OUT).elf: build/main.o $(RUST)
	$(CXX) -specs=$(DEVKITPRO)/libnx/switch.specs $(ARCH) -Wl,--gc-sections $^ $(LIBS) -o $@

$(OUT).nacp: Makefile
	nacptool --create "Marlow" "Red-Swingline" "0.1.0" $@

$(OUT).nro: $(OUT).elf $(OUT).nacp icon.jpg
	elf2nro $< $@ --icon=icon.jpg --nacp=$(OUT).nacp
