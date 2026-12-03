# LEGO Core

A Windows x86 mod loader for LEGO Star Wars III: The Clone Wars. The game loads the Direct3D 9 proxy at startup. The core discovers mods, checks their requirements, then registers game events and optional pages in the title menu.

## Build and install

Use Rust with the `i686-pc-windows-msvc` target, CMake 3.21 or later, and Visual Studio 2022 with the x86 C++ toolchain and Windows SDK.

The runtime is written in Rust. It forwards the Win32 Direct3D exports, loads and checks mods, dispatches events, and adapts the game's native menu and simulation hooks.

```powershell
cargo fetch --locked --manifest-path rust-core/Cargo.toml --target i686-pc-windows-msvc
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

### Package assets

A loaded mod can ship files in `mods/assets/<mod-id>/`. The ID comes from the
DLL descriptor or legacy manifest. For example, a mod with ID `custom-models`
can install `models/hero.glb`, `models/door.glb`, and their textures under that
directory. A different mod can look them up by supplying the provider's ID.

Check that `api->size` covers the `resolve_asset` field before calling it. From
`LEGO_READY` onward, `resolve_asset(id, "models/door.glb", NULL, 0)` returns
the number of UTF-16 code units to allocate, including the final NUL. Call it
again to fill the buffer. A result of zero indicates a missing file or an
unavailable mod. A result of -1 indicates invalid arguments.

The resolver provides the path. Pass the file contents to the model API
for GLB imports, or to a game adapter for native formats.

### Import a model

Check that `api->size` covers the `model` field. The model API in
[`lego_model.h`](include/lego_model.h) accepts an in-memory GLB 2.0 file and
returns an immutable view owned by LEGO Core. Release the view with the same
API. It contains indexed triangles, node transforms, PBR materials, embedded
PNG/JPEG data, and skin weights and inverse bind matrices. Export a self-contained
GLB without mesh compression, sparse accessors, or morph targets.
The original loader accepts up to four weights per vertex. A renderer that
supports up to eight can use `load_glb_skin8` and read the second set through
`secondary_influences`. Both sets are normalized together.

For a character, export on the target skeleton and preserve bone names. Use
`map_skin` to match joints to target bones and `skin_palette` to apply the
game's current pose in the authored basis. This API reuses the supplied pose
and does not play animations embedded in the GLB.

For static objects, name a separate mesh node `COLLIDER_<name>` to mark its
triangles as collision geometry. The view retains the node transform. An
adapter can use that geometry to build a static collider or keep the game's
original collision. The import API does not change rendering or physics in a
running level by itself.

## Verify compatibility

Run .\tests\test-compat.ps1 from the repository root. It tests the current dispatcher against a frozen API v1 fixture, including message mutation and tick delivery. Pass -BaselineDll to use a previously built copy of that fixture.

## License

Copyright (c) 2026 dakkaboy. Distributed under [GPL-3.0-only](LICENSE).
