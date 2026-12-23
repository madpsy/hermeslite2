cmake_minimum_required(VERSION 3.16)
project(hermeslite2 CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)
set(HL2_VERSION "dev" CACHE STRING "Version the programs report (set by scripts/release.sh)")
add_compile_definitions(HL2_VERSION="${HL2_VERSION}")
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

add_executable(hl2tool src/hl2tool.cpp)
target_compile_options(hl2tool PRIVATE -Wall -Wextra -Wpedantic)

# Windows (MinGW-w64; scripts/build-windows.sh): hl2tool only, with nothing to install beside it.
if(WIN32)
  enable_language(RC)
  target_sources(hl2tool PRIVATE src/hl2tool.rc)
  set_source_files_properties(src/hl2tool.rc PROPERTIES COMPILE_DEFINITIONS "HL2_RC_VERSION=${HL2_VERSION}"
    OBJECT_DEPENDS ${CMAKE_SOURCE_DIR}/src/hl2tool.manifest)
  target_compile_definitions(hl2tool PRIVATE _WIN32_WINNT=0x0A00)
  target_link_libraries(hl2tool PRIVATE ws2_32 iphlpapi)
  target_link_options(hl2tool PRIVATE -static -s)
  return()
endif()

find_package(Threads REQUIRED)
add_executable(hl2relay
  src/hl2relay/main.cpp src/hl2relay/relay.cpp src/hl2relay/radio.cpp src/hl2relay/agc.cpp
  src/hl2relay/timemap.cpp src/hl2relay/refclock.cpp src/hl2relay/stdout.cpp src/hl2relay/unpack.cpp src/hl2relay/util.cpp)
target_compile_options(hl2relay PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(hl2relay PRIVATE Threads::Threads)

add_executable(hl2relay_tests src/hl2relay/tests.cpp src/hl2relay/stdout.cpp src/hl2relay/unpack.cpp src/hl2relay/util.cpp)
target_compile_options(hl2relay_tests PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(hl2relay_tests PRIVATE Threads::Threads)
enable_testing()
add_test(NAME hl2relay_tests COMMAND hl2relay_tests)
