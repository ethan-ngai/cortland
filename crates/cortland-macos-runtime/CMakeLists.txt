cmake_minimum_required(VERSION 3.20)
project(CortlandMusicHost LANGUAGES C CXX ASM)
if(NOT APPLE OR NOT CMAKE_SYSTEM_PROCESSOR STREQUAL "arm64")
    message(FATAL_ERROR "The macOS music runtime requires Apple Silicon")
endif()
if(NOT EXISTS "${NATIVE_CORE}/native/macos/core_loader.cpp")
    message(FATAL_ERROR "Set NATIVE_CORE to the Native Core v0.2.0 source checkout")
endif()
if(NOT EXISTS "${CORTLAND_BRIDGE}")
    message(FATAL_ERROR "Set CORTLAND_BRIDGE to libcortland_macos_runtime.a")
endif()

set(host "${NATIVE_CORE}/native/macos")
add_subdirectory("${host}" upstream)
add_library(cortland-bridge STATIC IMPORTED)
set_target_properties(cortland-bridge PROPERTIES IMPORTED_LOCATION "${CORTLAND_BRIDGE}")
foreach(target IN ITEMS core-loader file-lock-tests)
    get_target_property(sources ${target} SOURCES)
    list(FILTER sources EXCLUDE REGEX "(^|/)(aapcs_printf[.](cpp|S)|platform_symbols[.]cpp|native_auth[.]S|file_lock_compat[.]cpp)$")
    set_property(TARGET ${target} PROPERTY SOURCES "${sources}")
    target_link_libraries(${target} PRIVATE cortland-bridge)
    set_target_properties(${target} PROPERTIES RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")
endforeach()
set_target_properties(core-loader PROPERTIES OUTPUT_NAME native-helper)
add_executable(arm-format-tests "${host}/aapcs_tests.S" "${host}/aapcs_tests.cpp")
target_link_libraries(arm-format-tests PRIVATE cortland-bridge libc-shim)
enable_testing()
add_test(NAME file-locks COMMAND file-lock-tests)
add_test(NAME arm-format COMMAND arm-format-tests)

# Only the upstream loader manipulates its C++ standard library containers.
file(WRITE "${CMAKE_BINARY_DIR}/symbol_map.cpp" [=[
#include <string>
#include <unordered_map>
using Symbols = std::unordered_map<std::string, void*>;
extern "C" void cortland_platform_symbols(void*, void (*)(void*, const char*, void*));
void add_platform_symbols(Symbols& symbols) {
    cortland_platform_symbols(&symbols, [](void* map, const char* key, void* value) {
        (*static_cast<Symbols*>(map))[key] = value;
    });
}
]=])
target_sources(core-loader PRIVATE "${CMAKE_BINARY_DIR}/symbol_map.cpp")
