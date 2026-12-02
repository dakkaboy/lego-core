# LEGO Core

A Windows x86 mod loader for LEGO Star Wars III: The Clone Wars. The game loads the Direct3D 9 proxy at startup. The core discovers mods, checks their requirements, then registers game events and optional pages in the title menu.

## Build and install

Use Zig 0.17.1, CMake 3.21 or later, and Visual Studio 2022 with the x86 C++ toolchain and Windows SDK.

```powershell
cmake -S . -B build -G "Visual Studio 17 2022" -A Win32
cmake --build build --config Release
cmake --install build --config Release --prefix build/package
```

With the game closed, back up any existing d3d9.dll and copy the package beside LEGOCloneWars.exe. Use the game menu for mod settings. The loader records dependency checks and load results in lego-core-status.ini beside the game. Settings apply at the next launch. Installing the core alone adds no mod pages. Multiplayer and graphics mods are installed separately. [Co-op project](https://github.com/dakkaboy/lego-network-coop)

## Write a mod

Place a Win32 DLL and a mod.ini in `mods/<your-mod>/`. For example:

```ini
[Mod]
Id=example
Version=1.0.0
Api=1
Library=example.dll
```

Export the two functions declared in [lego_mod.h](include/lego_mod.h). Return your event mask during initialization. Events cover presentation, device creation and reset, observed level changes, simulation ticks and synchronous messages. The multiplayer adapter also provides a host-side input filter. Event payloads are borrowed for the duration of a callback.

Use Requires for comma-separated mod IDs or exact versions such as example@1.0.0. Conflicts declares incompatible mods. ExclusiveHooks names hook sites that only one mod may own. Set Enabled=0 to skip a mod.

To add a title-menu page, set MenuLibrary to the name of a DLL in the same folder and export lego_menu_init_v1. Register a callback for the page title and up to five controls. The game handles navigation and Back. [Menu API](include/lego_menu.h)

## Verify compatibility

Run .\tests\test-compat.ps1 from the repository root. It tests the current dispatcher against a frozen API v1 fixture, including message mutation and tick delivery. Pass -BaselineDll to use a previously built copy of that fixture.

## License

Copyright (c) 2026 dakkaboy. Distributed under [GPL-3.0-only](LICENSE).
