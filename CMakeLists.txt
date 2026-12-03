cmake_minimum_required(VERSION 3.21)
project(lego_core LANGUAGES C CXX)
if(NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 4)
    message(FATAL_ERROR "Configure a Win32 Visual Studio build")
endif()
find_program(CARGO cargo REQUIRED)
option(LEGO_CORE_COMPAT "Build the console ABI compatibility check" OFF)
set(rust_manifest "${CMAKE_CURRENT_SOURCE_DIR}/rust-core")
set(rust_target "${CMAKE_CURRENT_BINARY_DIR}/cargo")
set(rust_platform i686-pc-windows-msvc)
set(rust_dll "${rust_target}/${rust_platform}/release/d3d9.dll")
file(GLOB rust_sources CONFIGURE_DEPENDS "${rust_manifest}/src/*.rs")

function(build_rust target directory artifact)
    set(output "${directory}/${rust_platform}/release/${artifact}")
    add_custom_command(OUTPUT "${output}"
        COMMAND "${CMAKE_COMMAND}" -E env "CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS=-Ctarget-feature=+crt-static"
                "${CARGO}" build --manifest-path "${rust_manifest}/Cargo.toml"
                --target "${rust_platform}" --target-dir "${directory}"
                --offline --locked --release ${ARGN}
        DEPENDS "${rust_manifest}/Cargo.toml" "${rust_manifest}/Cargo.lock"
                "${rust_manifest}/build.rs" src/proxy.def ${rust_sources} VERBATIM)
    add_custom_target("${target}" DEPENDS "${output}")
endfunction()

build_rust(lego_core_runtime "${rust_target}" d3d9.dll)
add_custom_target(d3d9 ALL
    COMMAND "${CMAKE_COMMAND}" -E make_directory "${CMAKE_CURRENT_BINARY_DIR}/$<CONFIG>"
    COMMAND "${CMAKE_COMMAND}" -E copy_if_different "${rust_dll}" "${CMAKE_CURRENT_BINARY_DIR}/$<CONFIG>/d3d9.dll"
    DEPENDS lego_core_runtime VERBATIM)
set(rust_runtime kernel32 user32 ntdll userenv ws2_32 dbghelp synchronization libcmt libcpmt libvcruntime libucrt)
if(LEGO_CORE_COMPAT)
    set(compat_target "${CMAKE_CURRENT_BINARY_DIR}/cargo-compat")
    build_rust(lego_core_test_runtime "${compat_target}" d3d9.lib --features compat-api)
    add_library(frozen-api-v1 SHARED tests/api_v1_fixture.c)
    add_executable(lego-core-compat tests/compat.cpp)
    target_include_directories(lego-core-compat PRIVATE include)
    set_property(TARGET lego-core-compat PROPERTY MSVC_RUNTIME_LIBRARY "MultiThreaded")
    add_dependencies(lego-core-compat lego_core_test_runtime)
    target_link_libraries(lego-core-compat PRIVATE "${compat_target}/${rust_platform}/release/d3d9.lib" ${rust_runtime})
endif()
install(FILES "${rust_dll}" DESTINATION .)
install(FILES lego-core.example.ini LICENSE DESTINATION .)
