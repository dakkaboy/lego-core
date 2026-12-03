#pragma once
#include <stdint.h>

/* Win32 PE DLL metadata, read from disk without running the module.
   Use ASCII for all strings, with a terminating NUL. Dependencies are comma-separated IDs
   (id@version for exact versions). Kind is Native (0), Multiplayer (1), or Graphics (2).
   For a menu exported by the same DLL, use LEGO_MOD_MENU_SELF in flags. */
enum LegoModKind { LEGO_MOD_NATIVE = 0, LEGO_MOD_MULTIPLAYER = 1, LEGO_MOD_GRAPHICS = 2 };
enum LegoModDescriptorFlags {
    LEGO_MOD_MENU_SELF = 1,
    /* The graphics DLL also exports the standard v1 event callbacks. */
    LEGO_MOD_GRAPHICS_EVENTS = 2
};
#define LEGO_MOD_DESCRIPTOR_V1_MAGIC 0x4F47454Cu
typedef struct LegoModDescriptorV1 {
    uint32_t magic, size, layout, api, kind, flags;
    int32_t priority;
    char id[64], version[32], requires[256], conflicts[256], exclusive_hooks[256];
} LegoModDescriptorV1;

/* Optional layout-1 extension for an existing separate menu DLL in the same folder.
   Set descriptor.size to sizeof(LegoModDescriptorWithMenuV1) and omit LEGO_MOD_MENU_SELF. */
typedef struct LegoModDescriptorWithMenuV1 {
    LegoModDescriptorV1 descriptor;
    char menu_library[64];
} LegoModDescriptorWithMenuV1;

#if defined(_MSC_VER)
#pragma section(".legomod", read)
#define LEGO_MOD_METADATA __declspec(allocate(".legomod")) __declspec(dllexport)
#else
#define LEGO_MOD_METADATA __attribute__((section(".legomod"), used, dllexport))
#endif
/* Define one record per DLL. Exporting it keeps the section in optimized builds. */
#ifdef __cplusplus
#define LEGO_MOD_DEFINE_V1(...) extern "C" LEGO_MOD_METADATA const LegoModDescriptorV1 lego_mod_descriptor_v1 = __VA_ARGS__
#define LEGO_MOD_DEFINE_WITH_MENU_V1(...) extern "C" LEGO_MOD_METADATA const LegoModDescriptorWithMenuV1 lego_mod_descriptor_v1 = __VA_ARGS__
#else
#define LEGO_MOD_DEFINE_V1(...) LEGO_MOD_METADATA const LegoModDescriptorV1 lego_mod_descriptor_v1 = __VA_ARGS__
#define LEGO_MOD_DEFINE_WITH_MENU_V1(...) LEGO_MOD_METADATA const LegoModDescriptorWithMenuV1 lego_mod_descriptor_v1 = __VA_ARGS__
#endif
