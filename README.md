# LEGO Core

A Windows x86 mod loader for LEGO Star Wars III: The Clone Wars. The game loads the Direct3D 9 proxy at startup. The core discovers mods, checks their requirements, then registers game events and optional pages in the title menu.

## Build and install

Use Rust with the `i686-pc-windows-msvc` target, CMake 3.21 or later, and Visual Studio 2022 with the x86 C++ toolchain and Windows SDK.

The runtime is written in Rust. It forwards the Win32 Direct3D exports, loads and checks mods, dispatches events, and adapts the game’s native menu and simulation hooks.

```powershell
cmake -S . -B build -G "Visual Studio 17 2022" -A Win32
cmake --build build --config Release
cmake --install build --config Release --prefix build/package
```

With the game closed, back up any existing d3d9.dll and copy the package beside LEGOCloneWars.exe. Use the game menu for mod settings. The loader records dependency checks and load results in lego-core-status.ini beside the game. Settings apply at the next launch. Installing the core alone adds no mod pages. Multiplayer and graphics mods are installed separately. [Co-op project](https://github.com/dakkaboy/lego-network-coop)

## Write a mod

Place a Win32 DLL directly in `mods/` or in its own subfolder. Include [lego_mod_descriptor.h](include/lego_mod_descriptor.h) and define one metadata record in the DLL:

```c
LEGO_MOD_DEFINE_V1({
    LEGO_MOD_DESCRIPTOR_V1_MAGIC, sizeof(LegoModDescriptorV1),
    1, 1, LEGO_MOD_NATIVE, 0, 0,
    "example", "1.0.0", "", "", ""
});
```

The loader reads this record before loading the DLL. It records malformed metadata, unsupported APIs, and missing dependencies in `lego-core-status.ini`. A subfolder can contain one DLL with a descriptor and any number of DLLs without descriptors. In `lego-core.ini`, add `example=0` under `[Mods]` to disable this mod.

Export the two functions declared in [lego_mod.h](include/lego_mod.h). Return your event mask during initialization. Events cover presentation, device creation and reset, observed level changes, simulation ticks and synchronous messages. The multiplayer adapter also provides a host-side input filter. Event payloads are borrowed for the duration of a callback.

The last three descriptor fields list required mods, conflicting mods, and exclusive hook sites. Use comma-separated IDs and `id@version` for dependencies that require an exact version. To add a title-menu page, set the `LEGO_MOD_MENU_SELF` flag and export `lego_menu_init_v1` from the same DLL. [Menu API](include/lego_menu.h)

Existing mods can keep `mods/<your-mod>/mod.ini` with `Id`, `Version`, `Api`, and `Library` in the `[Mod]` section. The loader uses this file when no DLL in that subfolder has a descriptor. For a separate menu DLL, name it in `LegoModDescriptorWithMenuV1` or keep the legacy `MenuLibrary` option.

## Verify compatibility

Run .\tests\test-compat.ps1 from the repository root. It tests the current dispatcher against a frozen API v1 fixture, including message mutation and tick delivery. Pass -BaselineDll to use a previously built copy of that fixture.

## License

Copyright (c) 2026 dakkaboy. Distributed under [GPL-3.0-only](LICENSE).
