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
    list(FILTER sources EXCLUDE REGEX "(^|/)(aapcs_printf[.](cpp|S)|core_loader[.]cpp|platform_symbols[.]cpp|native_auth[.]S|file_lock_compat[.]cpp)$")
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

# The v0.2.0 loader has no separate entry points for its C++ linker and
# subscriber session. Compile just those sections from the verified file.
set(loader "${host}/core_loader.cpp")
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${loader}")
file(SHA256 "${loader}" digest)
if(NOT digest STREQUAL "3b807ceb51c85e0555c85b8cf7d5c1e0d58e4e0f43f19d675c312e1c51592c81")
    message(FATAL_ERROR "Unexpected Native Core loader source")
endif()
file(READ "${loader}" source)
function(section output start end)
    string(FIND "${source}" "${start}" first)
    string(FIND "${source}" "${end}" last)
    if(first LESS 0 OR last LESS_EQUAL first)
        message(FATAL_ERROR "Missing loader section ${output}")
    endif()
    math(EXPR length "${last} - ${first}")
    string(SUBSTRING "${source}" ${first} ${length} part)
    set(${output} "${part}" PARENT_SCOPE)
endfunction()
section(headers "#include <unordered_map>" "static void no_finalize")
section(clear "static void clear_memory" "static void entry_not_supported")
section(diagnostics "if(argc>4 && std::string(argv[3])==\"--crash-test\"" "if(argc>4 && std::string(argv[3])==\"--sqlite-test\"")
section(session "if(argc>3 && (std::string(argv[3])==\"--wrapper-help\"" "if(argc>3 && std::string(argv[3])==\"--cf-string\"")
file(WRITE "${CMAKE_BINARY_DIR}/session.cpp" "${headers}
${clear}
extern \"C\" int storage_check(void*,const char*);
extern \"C\" int cortland_main(int,char**);
int main(int argc,char** argv) { return cortland_main(argc,argv); }
struct Symbol { const char* name; void* address; };
extern \"C\" void linker_start(void* ctx, void (*append)(void*, const char*, void*)) {
    linker::init();
    for (auto& s : shim::get_shimmed_symbols()) append(ctx, s.name, s.value);
    append(ctx, \"open\", (void*)shim::open_3);
}
extern \"C\" void linker_publish(const char* name, const Symbol* entries, size_t count) {
    std::unordered_map<std::string, void*> symbols;
    for (size_t i = 0; i < count; ++i) symbols[entries[i].name] = entries[i].address;
    linker::load_library(name, symbols);
}
extern \"C\" int cortland_session(int argc,char** argv,void* core) {
    ${diagnostics}
    ${session}
    return 0;
}")
target_sources(core-loader PRIVATE "${CMAKE_BINARY_DIR}/session.cpp")
target_include_directories(core-loader PRIVATE "${host}")
foreach(target IN ITEMS arm-format-tests file-lock-tests)
    target_link_options(${target} PRIVATE -Wl,-dead_strip)
endforeach()
