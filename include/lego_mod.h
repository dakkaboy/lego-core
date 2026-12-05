#pragma once
#include <stdint.h>
#include "lego_model.h"
#include "lego_gameplay.h"
#ifdef __cplusplus
extern "C" {
#endif
/* Win32 x86, __cdecl. All pointers passed to an event expire on return.
   Subscribe by returning the OR of desired event bits from lego_mod_init_v1.
   Call send only on the dispatch thread during a callback. Consumers can edit
   the caller-owned bytes and return nonzero to consume a custom message. */
enum LegoEvent { LEGO_READY=1, LEGO_DEVICE_CREATED=2, LEGO_DEVICE_RESET=4,
    LEGO_LEVEL_ENTER=8, LEGO_LEVEL_LEAVE=16, LEGO_CLOCK_CHANGED=32,
    LEGO_PRESENT=64, LEGO_MESSAGE=128, LEGO_SIMULATION_TICK=256, LEGO_BEFORE_PLAYER_INPUT=512,
    /* The Enhanced scene transport emits this before compositing each view.
       value is the borrowed IDirect3DDevice9. Restore any render state used. */
    LEGO_SCENE_DRAW=65536,
    /* Read-only scene inspection on the simulation thread. value is the level ID. */
    LEGO_SCENE_INSPECT=131072,
    LEGO_NATIVE_SHADER=262144 };
typedef struct LegoSceneDrawV1 {
    float world_to_clip[16];
    uint32_t width, height, view;
} LegoSceneDrawV1;
/* Host only, before authoritative input is applied and published. value is the player slot. */
typedef struct LegoPlayerInput { uint32_t held, pressed; uint8_t analog_x, analog_y, aim_x, aim_y; } LegoPlayerInput;
typedef struct LegoMessage {
    const char *topic;
    void *bytes;
    uint32_t size;
} LegoMessage;
enum LegoShaderStage { LEGO_VERTEX_SHADER = 1, LEGO_PIXEL_SHADER = 2 };
/* LEGO_NATIVE_SHADER describes a D3D9 shader created by the game. Read the
   original words during the callback. To replace it, set replacement and
   replacement_words, then return nonzero. Keep the replacement words alive
   after the callback returns. The new shader needs the same stage, profile
   and shader interface expected by the game's render pass. */
typedef struct LegoNativeShaderV1 {
    uint64_t fingerprint;
    uint32_t stage;
    const uint32_t *original;
    uint32_t original_words;
    const uint32_t *replacement;
    uint32_t replacement_words;
} LegoNativeShaderV1;
typedef int32_t (__cdecl *LegoShaderDrawV1)(uintptr_t device, void *context);
typedef struct LegoRenderApiV1 {
    uint32_t version, size;
    /* Call within LEGO_SCENE_DRAW. Accepts D3D9 Shader Model 2.0 or 3.0
       bytecode. The returned COM reference belongs to the caller. */
    int32_t (__cdecl *create_shader)(uintptr_t device, uint32_t stage,
                                    const uint32_t *bytecode, uint32_t words,
                                    uintptr_t *shader);
    /* Bind both stages for one callback, then restore D3D9 state. Zero selects
       fixed-function for that stage. Keep the existing render targets. */
    int32_t (__cdecl *with_shaders)(uintptr_t device, uintptr_t vertex, uintptr_t pixel,
                                   LegoShaderDrawV1 draw, void *context);
    void (__cdecl *release_shader)(uintptr_t shader);
} LegoRenderApiV1;
typedef struct LegoApiV1 {
    uint32_t version, size;
    int (__cdecl *send)(const char *topic, void *bytes, uint32_t size);
    /* Available if size covers this field. Paths are relative UTF-8 names.
       On success returns required UTF-16 units including NUL. The destination
       is written only if it fits. Pass NULL, 0 to query the size.
       Returns 0 for an unavailable asset or -1 for invalid arguments.
       Available from LEGO_READY. May be called from an asset worker thread. */
    int32_t (__cdecl *resolve_asset)(const char *mod_id, const char *path,
                                    uint16_t *output, uint32_t capacity);
    const LegoModelApiV1 *model; /* Available if size covers this field. */
    const LegoGameplayApiV1 *gameplay; /* Available if size covers this field. */
    const LegoRenderApiV1 *render; /* Available if size covers this field. */
} LegoApiV1;
/* value is a level id, observed simulation clock, or borrowed D3D9 device
   according to event type. LEGO_BEFORE_PLAYER_INPUT supplies the player slot
   and a message containing writable LegoPlayerInput. */
__declspec(dllexport) uint32_t __cdecl lego_mod_init_v1(const LegoApiV1 *api);
__declspec(dllexport) int __cdecl lego_mod_event_v1(uint32_t event, uintptr_t value, const LegoMessage *message);
#ifdef __cplusplus
}
#endif
