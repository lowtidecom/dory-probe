cmake_minimum_required(VERSION 3.12)

# Dory: Pico 2 by default. The Raspberry Pi Debug Probe accessory (debug_probe) still builds,
# but it has one UART connector, so it is not a Dory (docs/141: two USB-serial ports).
set(PICO_BOARD pico2 CACHE STRING "Board type")

set(CMAKE_BUILD_TYPE RelWithDebInfo)

include(pico_sdk_import.cmake)

set(FREERTOS_KERNEL_PATH ${CMAKE_CURRENT_LIST_DIR}/freertos)
include(FreeRTOS_Kernel_import.cmake)

project(debugprobe)

pico_sdk_init()

add_executable(debugprobe
        src/probe_config.c
        src/main.c
        src/usb_descriptors.c
        src/probe.c
        src/cdc_uart.c
        src/get_serial.c
        src/sw_dp_pio.c
        src/jtag_pio.c
        src/tusb_edpt_handler.c
        src/autobaud.c
        src/dory_engine.c
        src/dory_button.c
        src/dory_lock.c
        src/dory_la.c
        src/dory_trig.c
)

target_sources(debugprobe PRIVATE
        CMSIS_DAP/CMSIS/DAP/Firmware/Source/DAP.c
        CMSIS_DAP/CMSIS/DAP/Firmware/Source/JTAG_DP.c
        CMSIS_DAP/CMSIS/DAP/Firmware/Source/DAP_vendor.c
        CMSIS_DAP/CMSIS/DAP/Firmware/Source/SWO.c
        #CMSIS_DAP/CMSIS/DAP/Firmware/Source/SW_DP.c
        )

target_include_directories(debugprobe PRIVATE
        CMSIS_DAP/CMSIS/DAP/Firmware/Include/
        CMSIS_DAP/CMSIS/Core/Include/
        include/
        )

target_compile_options(debugprobe PRIVATE -Wall)

pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/probe.pio)
pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/probe_oen.pio)
pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/autobaud.pio)
pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/swo_rx.pio)
pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/jtag_seq.pio)
pico_generate_pio_header(debugprobe ${CMAKE_CURRENT_LIST_DIR}/src/trig.pio)

target_include_directories(debugprobe PRIVATE src)

# add version
# BYPRODUCTS: without it Ninja decides what's stale before this runs, so a new commit's header didn't
# recompile dory_engine.c and the image kept the last build's PROBE_VERSION (seen 2026-12-04)
add_custom_target(version
        ${CMAKE_SOURCE_DIR}/get-version.sh
        BYPRODUCTS ${CMAKE_BINARY_DIR}/generated/probe/version.h
        WORKING_DIRECTORY ${CMAKE_BINARY_DIR}
)

target_include_directories(debugprobe PRIVATE
        ${CMAKE_BINARY_DIR}/generated
        )

add_dependencies(debugprobe version)

target_compile_definitions (debugprobe PRIVATE
	PICO_RP2040_USB_DEVICE_ENUMERATION_FIX=1
    PICO_ENABLE_USB_RESET_VIA_VENDOR_INTERFACE=1
    # `dory reboot` (request 0x02 on the reset interface): the SDK's default, set here so it can't drift
    PICO_USB_RESET_SUPPORT_RESET_TO_FLASH_BOOT=1
    PICO_USB_RESET_SUPPORT_RESET_TO_BOOTSEL=1
)

# Dory's lock (src/dory_lock.c): a bench build can keep the level in RAM only, so `dory reboot` puts it back to full
option(DORY_LOCK_RAM_ONLY "keep the lock's level in RAM, not in flash (bench builds only)" OFF)
if (DORY_LOCK_RAM_ONLY)
    target_compile_definitions(debugprobe PRIVATE DORY_LOCK_RAM_ONLY=1)
endif()

if (NOT PICO_BOARD STREQUAL "debug_probe")
    set_target_properties(debugprobe PROPERTIES
        OUTPUT_NAME "dory_on_${PICO_BOARD}"
    )
endif ()

target_link_libraries(debugprobe PRIVATE
        pico_multicore
        pico_stdlib
        pico_usb_reset
        pico_unique_id
        tinyusb_device
        tinyusb_board
        hardware_pio
        hardware_dma
        hardware_irq
        hardware_clocks
        FreeRTOS-Kernel
        FreeRTOS-Kernel-Heap1
)

# Code runs from flash (XIP), except the hot paths: whole files listed in ld/default_text_excludes.incl, and
# functions marked __not_in_flash_func. The RAM that frees goes to the logic analyser's buffer (dory_la.c).
# Which code goes where: DORY-NEXT.md, "Code in flash, hot paths in RAM".
pico_add_linker_script_override_path(debugprobe ${CMAKE_CURRENT_LIST_DIR}/ld
        FILES default_text_excludes.incl default_rodata_excludes.incl)

pico_add_extra_outputs(debugprobe)
