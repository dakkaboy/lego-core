#pragma once
#include <stdint.h>
#include "lego_model.h"

/* Payloads are borrowed for one callback. The return value LEGO_HANDLED skips
   a script, animation or cutscene request, substitutes a character ID, or
   suppresses the player's native rig submission.
   Dispatch stops at the first mod that handles the event. */
/* In co-op, only the host receives the script, animation and cutscene veto
   callbacks, and only inside synchronized simulation frames. Matching calls
   on the guest use the recorded result. Callbacks should only inspect the
   payload and return a decision. Character substitution is solo-only. */
enum LegoHookResult { LEGO_CONTINUE = 0, LEGO_HANDLED = 1 };
enum LegoGameplayEvent {
    LEGO_BEFORE_SCRIPT_COMMAND = 1024,
    LEGO_BEFORE_ANIMATION = 2048,
    LEGO_BEFORE_CUTSCENE = 4096,
    LEGO_BEFORE_CHARACTER_SPAWN = 8192,
    /* Observe named built-in SCP commands. Callback return values are ignored. */
    LEGO_SCRIPT_DISPATCH = 16384,
    /* Render thread, before the native visibility test. Available in co-op. */
    LEGO_BEFORE_PLAYER_MODEL = 32768
};

typedef struct LegoScriptCallV1 {
    const char *command;
    const char *const *arguments;
    uint32_t argument_count;
} LegoScriptCallV1;

typedef struct LegoCutsceneRequestV1 {
    const char *name;
    int32_t next_level;
    uint32_t flags;
} LegoCutsceneRequestV1;

typedef struct LegoCharacterSpawnV1 {
    uint32_t original_character;
    /* Set a game character ID and return LEGO_HANDLED to substitute it. */
    uint32_t character;
} LegoCharacterSpawnV1;

typedef struct LegoPlayerModelV1 {
    uint32_t slot, character, joint_count;
    /* Native model basis. Each matrix is 16 floats. The joint array uses the
       resident rig's palette order. Copy any data needed after the callback. */
    const float *model_to_world;
    const float *joint_to_model;
} LegoPlayerModelV1;

typedef struct LegoNpcSpawnV1 {
    uint32_t character;
    float position[3];
} LegoNpcSpawnV1;

typedef struct LegoEnvironmentSpawnV1 {
    uint64_t template_key;
    uint32_t id;
    float position[3];
} LegoEnvironmentSpawnV1;

typedef struct LegoGlbEnvironmentV1 {
    uint64_t carrier_key;
    const void *glb;
    uint32_t glb_length;
    uint32_t collider_node;
} LegoGlbEnvironmentV1;

typedef struct LegoPlayerReplacementV1 {
    uint32_t slot, character;
    const void *glb;
    uint32_t glb_length;
    /* Native palette index for each joint in the GLB skin, in GLB order. */
    const uint32_t *joint_indices;
    uint32_t joint_count;
} LegoPlayerReplacementV1;

typedef struct LegoPlayerReplacementStatsV1 {
    uint32_t draws, deformed_frames, suppressed_submissions;
} LegoPlayerReplacementStatsV1;

typedef struct LegoGameplayApiV1 {
    uint32_t version, size;
    /* Returns a mask of installed LegoGameplayEvent values. Query from READY. */
    uint32_t (__cdecl *available_events)(void);
    /* Queue one native NPC from a co-op host's simulation tick. Returns 1 when
       the synchronized frame accepts the request, or 0 if unavailable or invalid. */
    int (__cdecl *queue_npc_spawn)(const LegoNpcSpawnV1 *request);
    /* Register from LEGO_READY. Co-op peers must register the same replacements
       before connecting. Applies when the next level
       constructs a group-11 shape with this key. The key is FNV-1a 64 of
       vertex_count, polygon_count (u32 LE), vertex XYZ (f32 LE) and polygon
       records (five u16 LE each) in original DNO order. Every instance sharing
       that key is replaced. Supports up to 256 triangles per mesh, using the
       default solid surface. LEGO Core copies the cooked mesh and retains it
       until process exit. Returns 1 on registration, 0 otherwise. */
    int (__cdecl *replace_static_collider)(uint64_t original_key, const LegoColliderMeshV1 *mesh);
    /* Number of native shape constructions using the replacement in this process. */
    uint32_t (__cdecl *static_collider_instances)(uint64_t original_key);
    /* Register one replacement for a player slot from LEGO_READY. Copies the
       GLB and mapping. Requires Enhanced's scene transport. Supports one skin,
       opaque and alpha-mask materials with PNG or JPEG base color and up to
       65,536 vertices. Author the bind pose in the native rig's basis. A rigid GLB uses a zero joint count.
       Returns a LegoModelResult. */
    int32_t (__cdecl *replace_player_model)(const LegoPlayerReplacementV1 *request);
    /* Returns 1 and fills the counters for a registered slot. */
    int (__cdecl *player_replacement_stats)(uint32_t slot, LegoPlayerReplacementStatsV1 *out);
    /* Copy an alternative mesh in LEGO_READY, using the same DNO key as
       replace_static_collider. Each key can use one of the two registration modes. */
    int (__cdecl *register_live_collider)(uint64_t original_key, const LegoColliderMeshV1 *mesh);
    /* Queue a registered mesh from the host's synchronized simulation tick.
       Applies to one unique attached group-11 scene collider in the current
       level. Returns 1 on queueing, 0 otherwise. */
    int (__cdecl *queue_live_collider)(uint64_t original_key);
    /* Number of successful live applications in this process. */
    uint32_t (__cdecl *live_collider_swaps)(uint64_t original_key);
    /* Queue a native environment object from the host's simulation tick.
       Use a nonzero ID unique within the level and the original DNO key of
       a unique resident, cloneable template. The game owns the instance. */
    int (__cdecl *queue_environment_spawn)(const LegoEnvironmentSpawnV1 *request);
    /* Query on the game thread. Returns 1 while the ID belongs to an active
       scene object in the current level. */
    int (__cdecl *environment_object_present)(uint32_t id);
    /* Register identical assets on both peers from LEGO_READY. Copies the
       rigid GLB and cooks the selected COLLIDER_ node in the game basis.
       carrier_key selects a resident group-11 scene body to clone privately.
       The original body and model stay in place. Returns LegoModelResult. */
    int32_t (__cdecl *register_glb_environment)(const LegoGlbEnvironmentV1 *asset, uint64_t *key);
    /* Queue on the host's synchronized tick. Set template_key to the asset key
       returned by registration. The model and collider last until level unload. */
    int (__cdecl *queue_glb_environment_spawn)(const LegoEnvironmentSpawnV1 *request);
} LegoGameplayApiV1;
