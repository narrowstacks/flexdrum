# SPDX-License-Identifier: GPL-2.0-or-later
cmake_minimum_required(VERSION 3.13)

# The radio is not used, so the pico2 image also runs on a Pico 2 W.
set(PICO_BOARD pico2 CACHE STRING "the board")
if(NOT PICO_SDK_PATH AND DEFINED ENV{PICO_SDK_PATH})
  set(PICO_SDK_PATH $ENV{PICO_SDK_PATH})
endif()
if(NOT EXISTS "${PICO_SDK_PATH}/pico_sdk_init.cmake")
  message(FATAL_ERROR "pass -DPICO_SDK_PATH=<a pico-sdk 2.2.0 checkout>")
endif()
include("${PICO_SDK_PATH}/pico_sdk_init.cmake")

project(pico_scsi_bridge VERSION 0.1.0 LANGUAGES C CXX ASM)
set(CMAKE_C_STANDARD 11)
pico_sdk_init()

add_executable(pico_scsi_bridge
  src/main.c
  src/bridge.c
  src/usb.c
  upstream/sc_pico_scsi.c
  upstream/sc_pico_scsi_bus.c
)
target_include_directories(pico_scsi_bridge PRIVATE src upstream)
target_compile_definitions(pico_scsi_bridge PRIVATE
  BRIDGE_VERSION="${PROJECT_VERSION}"
  PICO_CORE1_STACK_SIZE=0x1000
)
target_compile_options(pico_scsi_bridge PRIVATE -Wall -Wextra)
target_link_libraries(pico_scsi_bridge
  pico_stdlib pico_multicore pico_unique_id tinyusb_device)
pico_set_program_name(pico_scsi_bridge "Pico SCSI bridge")
# UART output would use GPIO 0 and 1, which are SCSI data lines.
pico_enable_stdio_uart(pico_scsi_bridge 0)
pico_enable_stdio_usb(pico_scsi_bridge 0)
pico_add_extra_outputs(pico_scsi_bridge)
