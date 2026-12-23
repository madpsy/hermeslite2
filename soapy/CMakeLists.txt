# The SoapySDR driver "hermeslite2": a module for the SoapySDR installed here (SoapySDR loads only modules of its own
# ABI version). Built on its own, as SoapySDR is needed only for this:
#   cmake -S soapy -B build/soapy && cmake --build build/soapy && sudo cmake --install build/soapy
cmake_minimum_required(VERSION 3.16)
project(SoapyHermesLite2 CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(HL2_VERSION "dev" CACHE STRING "Version the driver reports (set by scripts/release.sh)")
if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
  set(CMAKE_BUILD_TYPE Release)
endif()
set(CMAKE_CXX_FLAGS_RELEASE "-O3 -DNDEBUG")

find_package(SoapySDR CONFIG REQUIRED)
find_package(Threads REQUIRED)

# the radio's side is hl2relay's code, compiled in: the relay itself isn't used
set(RELAY ${CMAKE_CURRENT_SOURCE_DIR}/../src/hl2relay)
add_library(hl2soapy_core STATIC ddcstream.cpp wideband.cpp ${RELAY}/unpack.cpp ${RELAY}/stdout.cpp ${RELAY}/radio.cpp ${RELAY}/agc.cpp ${RELAY}/timemap.cpp
  ${RELAY}/refclock.cpp ${RELAY}/util.cpp)
target_include_directories(hl2soapy_core PUBLIC ${CMAKE_CURRENT_SOURCE_DIR} ${RELAY})
target_compile_options(hl2soapy_core PRIVATE -Wall -Wextra -Wpedantic -fvisibility=hidden)
target_link_libraries(hl2soapy_core PUBLIC Threads::Threads)
if(CMAKE_CXX_COMPILER_ID STREQUAL "GNU")
  # (the filters' loops take a quarter longer with it, on a Raspberry Pi 5)
  set_source_files_properties(wideband.cpp PROPERTIES COMPILE_OPTIONS -fno-predictive-commoning)
endif()

SOAPY_SDR_MODULE_UTIL(TARGET hermeslite2Support SOURCES SoapyHermesLite2.cpp LIBRARIES hl2soapy_core)
target_compile_definitions(hermeslite2Support PRIVATE HL2_VERSION="${HL2_VERSION}")
target_compile_options(hermeslite2Support PRIVATE -Wall -Wextra -fvisibility=hidden)

option(HL2_SOAPY_TESTS "Build the tests" ON)
if(HL2_SOAPY_TESTS)
  enable_testing()
  add_executable(ddcstream_test test/ddcstream_test.cpp)
  target_link_libraries(ddcstream_test PRIVATE hl2soapy_core)
  add_test(NAME ddcstream COMMAND ddcstream_test)
  add_executable(wideband_test test/wideband_test.cpp)
  target_link_libraries(wideband_test PRIVATE hl2soapy_core)
  add_test(NAME wideband COMMAND wideband_test)
  add_executable(fakeradio test/fakeradio.cpp)
  target_link_libraries(fakeradio PRIVATE Threads::Threads)
  add_executable(driver_test test/driver_test.cpp)
  target_link_libraries(driver_test PRIVATE SoapySDR Threads::Threads)
  foreach(t fakeradio driver_test ddcstream_test wideband_test)
    target_compile_options(${t} PRIVATE -Wall -Wextra)
  endforeach()
endif()
