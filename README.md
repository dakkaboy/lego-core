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

With the game closed, back up any existing d3d9.dll and copy the package beside LEGOCloneWars.exe. Use the game menu for mod settings. The loader records dependency checks and load results in lego-core-status.log beside the game. Settings apply at the next launch. Installing the core alone adds no mod pages. Multiplayer and graphics mods are installed separately. [Co-op project](https://github.com/dakkaboy/lego-network-coop)

## Write a mod

Place a Win32 DLL directly in `mods/` or in its own subfolder. Include [lego_mod_descriptor.h](include/lego_mod_descriptor.h) and define one metadata record in the DLL:

```c
LEGO_MOD_DEFINE_V1({
    LEGO_MOD_DESCRIPTOR_V1_MAGIC, sizeof(LegoModDescriptorV1),
    1, 1, LEGO_MOD_NATIVE, 0, 0,
    "example", "1.0.0", "", "", ""
});
```

The loader reads this record before loading the DLL. It records malformed metadata, unsupported APIs, and missing dependencies in `lego-core-status.log`. A subfolder can contain one DLL with a descriptor and any number of DLLs without descriptors. Mod switches and graphics settings are stored per Windows user under `HKEY_CURRENT_USER\Software\LEGO Core\Star Wars III`.

Export the two functions declared in [lego_mod.h](include/lego_mod.h). Return your event mask during initialization. Events cover presentation, device creation and reset, observed level changes, simulation ticks and synchronous messages. The multiplayer adapter also provides a host-side input filter. Event payloads are borrowed for the duration of a callback.

The last three descriptor fields list required mods, conflicting mods, and exclusive hook sites. Use comma-separated IDs and `id@version` for dependencies that require an exact version. To add a title-menu page, set the `LEGO_MOD_MENU_SELF` flag and export `lego_menu_init_v2` from the same DLL. [Menu API](include/lego_menu.h)

### Package assets

A loaded mod can ship files in `mods/assets/<mod-id>/`. The ID comes from the
DLL descriptor. For example, a mod with ID `custom-models`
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


### Player model rendering

Call `gameplay->replace_player_model` from `LEGO_READY` to replace the
matching player slot and character. Supply the GLB bytes and the native bone
index for each joint in the GLB skin. Core skins the mesh and draws it through
Enhanced, including when DLAA and RTX are off. The supplied GLB can be freed
on return. The built-in renderer supports opaque or alpha-masked base color textures
and meshes in the game's bind-pose basis. `player_replacement_stats` reports draw, deformation
and native-submission counts.

Subscribe to `LEGO_BEFORE_PLAYER_MODEL` to read the submitted player's
model transform and live rig palette. The callback runs before the native
visibility test and can fire more than once for the same player in a frame.
Return `LEGO_HANDLED` to suppress that rig submission once your renderer is
ready to replace it.

Enhanced supplies `LEGO_SCENE_DRAW` for the scene color and depth before
compositing. Use the supplied camera matrix to draw your imported GLB and
restore the Direct3D state before returning. Both events are local to the
renderer in co-op.

### Custom shaders

With Enhanced's `LEGO_SCENE_DRAW` event, a mod can draw its own geometry using
D3D9 vertex and pixel shaders. Check that `api->size` covers `render` and that
`render->size` covers the functions you call. Compile HLSL to `vs_2_0`,
`vs_3_0`, `ps_2_0`, or `ps_3_0` bytecode and load it with
`render->create_shader` during the event. The length is in 32-bit words.

Pass the shader handles and a draw callback to `render->with_shaders`. Inside
the callback, set your constants, textures and vertex declaration and draw
into the current scene targets. The SDK restores D3D9 state after the callback.
Keep the current render targets and avoid resetting the device from the draw
callback. Release owned shader handles when the mod drops them. Recreate
handles for a new device. Call these functions on the render thread.

### Replacing a game shader

Subscribe to `LEGO_NATIVE_SHADER` to see D3D9 Shader Model 2.0 and 3.0
shaders as they are created.
The event supplies the shader stage, original bytecode and a 64-bit FNV-1a
fingerprint of its little-endian bytes. Match the stage and bytecode before
setting the replacement pointer and its length in 32-bit words. Return a
nonzero value to claim the event. Keep replacement bytecode resident for the
duration of game startup and shader creation.

The replacement must use the same shader profile, inputs, outputs, constants
and samplers as the affected pass. Core keeps the original when the replacement
fails validation or D3D9 rejects it. This event works through the game's D3D9
device hook without Enhanced.

### Gameplay hooks

Subscribe to `LEGO_SCENE_INSPECT` to read scene objects on the simulation
thread. The event passes the level ID as `value`. In co-op it runs on both
peers with a Multiplayer build that supports the scene inspection event.
Check that `gameplay->size` covers `scene_get` before using the inspection API.

`scene_list` lists supported native LED objects with scene bodies. Pass a
null buffer and zero capacity to get the required row count. `scene_find`
takes a collision object name and an optional radius around its scene placement.
If multiple objects match, it returns `LEGO_SCENE_AMBIGUOUS`. The SDK
assigns IDs to verified `Shiny_S_Crate_2` placements in Rookies A and the
Republic hub. Destroy Malevolence A uses the original named GIZ Blowup records
linked to the objects in the temporary LED scene. Those records supply
`placement`, including for moving objects. In that same area, other prefab
instances use their original GSC resource, POI index and the instance number
relative to named GIZ records in the same scene. This removes the change in
the engine's allocation counter between loads. Their `placement` comes from
the current scene owner. An ID of zero means the SDK lacks a confirmed source.
`scene_get` resolves a nonzero ID in the current scene. `position` is the current physics body's location.
Both locations use game coordinates. Other scenes can resolve named GIZ
placements. With the current Multiplayer build, Core also pins a numbering
origin for each synchronized level load. It uses the first named placement
or, when the scene has no named placements, the first verified prefab instance.
For actor colliders, the ID also includes the rig part name and the actor's
verified scene placement or synchronized identity. In Destroy Malevolence B,
C-3PO's four rig colliders resolve by the original scene actor even before
Multiplayer has registered it. Use the existing actor API to inspect the actor
itself and the spawn API to manage SDK-spawned clones.

RTS pad rigs use their original gizmo and rig part when the native collider
links to that gizmo. In Liberty on Ryloth A, Weapons Factory A, and The Zillo
Beast A, the verified pad decorations and builder prefabs use their GSC, POI
and horizontal placement. The named AAT turret in Liberty on Ryloth A and
the turret on the original RTS pad in The Zillo Beast A use their scene actor
identities.

Debris tracked by Multiplayer receives an ID for its synchronized birth.
That ID belongs to one level load. Look up a new ID after a reload or when
the game creates a replacement piece.

`scene_list` reflects the bodies active at the time of inspection. To verify
the identity of an RTS unit across loads, compare its parts after the same
native spawn order has run in each load. For example, the Homing Spider
Droid in Battle of Geonosis has 15 colliders that appear together when its
RTS order runs. The order can finish on a different simulation tick after
a reload.

Check that `api->size` covers `gameplay`. Return the desired event bits from
`lego_mod_init_v1` and query `available_events()` at `LEGO_READY`. The adapter
checks the executable and the original instructions at each hook before
installing it.

| Event | Payload | What the mod can do |
| --- | --- | --- |
| `LEGO_SCRIPT_DISPATCH` | `LegoScriptCallV1` | Observe named built-in SCP commands and their arguments before dispatch. |
| `LEGO_BEFORE_SCRIPT_COMMAND` | `LegoScriptCallV1` | Handle `SetState` or `SendToModule` and skip that native command. |
| `LEGO_BEFORE_ANIMATION` | `LegoScriptCallV1` | Handle a `ContextSetAnimation` request before it changes the pose. |
| `LEGO_BEFORE_CUTSCENE` | `LegoCutsceneRequestV1` | Decline a named cutscene request before the game enqueues it. |
| `LEGO_BEFORE_CHARACTER_SPAWN` | `LegoCharacterSpawnV1` | Substitute another game character ID before the native constructor runs. |

The event value is the current level ID. Arguments are borrowed copies, valid
during the callback. The first `LEGO_HANDLED` stops dispatch for a mutable
event. Other mods still receive the observation event. A replacement character
uses the native constructor with the original spawn context.

With Multiplayer enabled, the script, animation and cutscene veto callbacks
run on the host during synchronized simulation frames. The guest applies the
recorded veto before the native call, using its position in the frame and its
arguments to identify the call. Keep these callbacks free of gameplay side
effects. The session checks that both clients installed the same hooks.
Built-in command observation and character substitution are solo-only.

In co-op, the host receives `LEGO_SIMULATION_TICK` before the native tick and can
call `queue_npc_spawn` once in that callback. The request names a built-in
character ID and its world-space position. A return value of 1 means the request
was queued. Multiplayer records the native constructor outcome in the frame it
sends to the guest. The guest runs the same constructor with the recorded input.
This call requires the matching Multiplayer protocol on both clients.

To switch an existing group-11 scene collider during play, call
`register_live_collider` on both clients from `LEGO_READY` with the original
DNO key and the same cooked mesh. On the host, call `queue_live_collider`
from `LEGO_SIMULATION_TICK`. It is applied once to a unique matching body in
the current level. The adapter keeps the body and its transform and reinserts
it so the physics world updates its spatial index. The return value reports
queueing. Multiplayer checks that the two applications have the same outcome.

`queue_environment_spawn` clones a stock scene object on both clients. Call
it on the host from `LEGO_SIMULATION_TICK` with a nonzero object ID, the
original DNO key of a unique resident template, and a world-space position.
The adapter supports templates with the native scene cloning interface.
`environment_object_present` checks live scene membership on the game thread.
IDs are scoped to a level, with up to 16 SDK instances per level. The game
owns the render instance and physics body and removes them on level unload.

For a custom object, register a rigid GLB on both peers in `LEGO_READY` using
`register_glb_environment`. Pass the index of its `COLLIDER_` node and the DNO
key of a resident group-11 body that Core can clone in the target level.
Use the returned asset key in `queue_glb_environment_spawn` on the host's
simulation tick. Positions and asset keys travel through Multiplayer. The
connection checks the registered asset keys on both clients. The physics mesh
uses the native solid surface and accepts up to 256 triangles. The GLB render
uses Enhanced's scene transport and accepts opaque or alpha-mask materials
with base color factors, vertex colors and embedded PNG or JPEG base color
textures. Render instances and physics bodies leave with the level.

## Verify compatibility

Run .\tests\test-compat.ps1 from the repository root. It tests the current dispatcher against a frozen API v1 fixture, including message mutation and tick delivery. Pass -BaselineDll to use a previously built copy of that fixture.

## License

Copyright (c) 2026 dakkaboy. Distributed under [GPL-3.0-only](LICENSE).
