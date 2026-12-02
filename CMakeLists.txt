cmake_minimum_required(VERSION 3.21)
project(lego_core LANGUAGES CXX)
if(NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 4)
    message(FATAL_ERROR "Configure a Win32 Visual Studio build")
endif()
find_program(ZIG zig REQUIRED)
file(GLOB core_sources CONFIGURE_DEPENDS src/*.zig adapter/*.zig)
set(obj "${CMAKE_CURRENT_BINARY_DIR}/core.obj")
add_custom_command(OUTPUT "${obj}"
    COMMAND "${ZIG}" build-obj -O ReleaseSafe -target x86-windows-msvc -fllvm -fcompiler-rt
            --dep game_adapter "-Mroot=${CMAKE_CURRENT_SOURCE_DIR}/src/d3d9.zig"
            "-Mgame_adapter=${CMAKE_CURRENT_SOURCE_DIR}/adapter/proxy.zig"
            "-femit-bin=${obj}"
    DEPENDS ${core_sources} VERBATIM)
add_library(d3d9 SHARED "${obj}" src/proxy.def)
set_target_properties(d3d9 PROPERTIES LINKER_LANGUAGE CXX)
target_link_libraries(d3d9 PRIVATE user32 kernel32 libcmt)
install(TARGETS d3d9 RUNTIME DESTINATION .)
install(FILES lego-core.example.ini LICENSE DESTINATION .)
