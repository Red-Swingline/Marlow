# Runs inside the devkitPro image; use ../build-switch.sh.
include $(DEVKITPRO)/libnx/switch_rules

OUT    := ../marlow
RUST   := ../target/aarch64-unknown-none/release/libmarlow_ffi.a
ARCH   := -march=armv8-a+crc+crypto -mtune=cortex-a57 -mtp=soft -fPIE
CFLAGS := -O2 -Wall -Wextra -ffunction-sections $(ARCH) -D__SWITCH__ -I$(DEVKITPRO)/libnx/include

all: $(OUT).nro

build/main.o: source/main.c Makefile
	@mkdir -p build
	$(CC) $(CFLAGS) -c $< -o $@

$(OUT).elf: build/main.o $(RUST)
	$(CXX) -specs=$(DEVKITPRO)/libnx/switch.specs $(ARCH) -Wl,--gc-sections $^ -L$(DEVKITPRO)/libnx/lib -lnx -lm -o $@

$(OUT).nacp: Makefile
	nacptool --create "Marlow" "Red-Swingline" "0.0.1" $@

$(OUT).nro: $(OUT).elf $(OUT).nacp
	elf2nro $< $@ --icon=$(DEVKITPRO)/libnx/default_icon.jpg --nacp=$(OUT).nacp
