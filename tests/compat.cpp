#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <wchar.h>

#include "lego_mod.h"

extern "C" int __cdecl lego_core_test_adapter();

using Init = uint32_t (__cdecl *)(const LegoApiV1 *);
using Event = int (__cdecl *)(uint32_t, uintptr_t, const LegoMessage *);
extern "C" int __cdecl lego_core_events_register(Init, Event, int32_t, const wchar_t *, size_t);
extern "C" int __cdecl lego_core_events_emit(uint32_t, uintptr_t, const LegoMessage *);
extern "C" void __cdecl lego_core_scene_draw_v1(uintptr_t, const float *, uint32_t, uint32_t, uint32_t);

static unsigned order;
static const LegoGameplayApiV1 *gameplay;

static uint32_t __cdecl subscribeGameplay(const LegoApiV1 *api) {
    if (api->size < sizeof(LegoApiV1) || !api->gameplay ||
        api->gameplay->version != 1 || api->gameplay->size < sizeof(LegoGameplayApiV1))
        return 0;
    gameplay = api->gameplay;
    return LEGO_BEFORE_CHARACTER_SPAWN | LEGO_BEFORE_CUTSCENE | LEGO_SCRIPT_DISPATCH;
}
static int __cdecl replaceCharacter(uint32_t event, uintptr_t, const LegoMessage *message) {
    if (event != LEGO_BEFORE_CHARACTER_SPAWN || message->size != sizeof(LegoCharacterSpawnV1))
        return LEGO_CONTINUE;
    auto *spawn = static_cast<LegoCharacterSpawnV1 *>(message->bytes);
    if (spawn->original_character != 184) return LEGO_CONTINUE;
    spawn->character = 181;
    return LEGO_HANDLED;
}
static int __cdecl cancelCutscene(uint32_t event, uintptr_t, const LegoMessage *message) {
    if (event != LEGO_BEFORE_CUTSCENE || message->size != sizeof(LegoCutsceneRequestV1))
        return LEGO_CONTINUE;
    const auto *request = static_cast<const LegoCutsceneRequestV1 *>(message->bytes);
    return request->next_level == 70 ? LEGO_HANDLED : LEGO_CONTINUE;
}
static uint32_t __cdecl subscribe(const LegoApiV1 *api) {
    if (api->size < sizeof(LegoApiV1) || !api->model ||
        api->model->version != 1 || api->model->size < sizeof(LegoModelApiV1))
        return 0;
    const LegoModelV1 *model = nullptr;
    return api->model->load_glb(nullptr, 0, &model) == LEGO_MODEL_INVALID_ARGUMENT
        ? LEGO_PRESENT : 0;
}
static int __cdecl first(uint32_t, uintptr_t, const LegoMessage *) { order = order * 10 + 1; return 1; }
static int __cdecl second(uint32_t, uintptr_t, const LegoMessage *) { order = order * 10 + 2; return 1; }
static int __cdecl third(uint32_t, uintptr_t, const LegoMessage *) { order = order * 10 + 3; return 1; }

static unsigned sceneCalls;
static uint32_t __cdecl subscribeRender(const LegoApiV1 *) {
    return static_cast<uint32_t>(LEGO_BEFORE_PLAYER_MODEL) | LEGO_SCENE_DRAW;
}
static int __cdecl renderFixture(uint32_t event, uintptr_t value, const LegoMessage *message) {
    if (event == LEGO_BEFORE_PLAYER_MODEL) {
        const auto *player = static_cast<const LegoPlayerModelV1 *>(message->bytes);
        if (message->size == sizeof(*player) && player->slot == 0 && player->character == 191)
            return LEGO_HANDLED;
    }
    if (event == LEGO_SCENE_DRAW) {
        const auto *scene = static_cast<const LegoSceneDrawV1 *>(message->bytes);
        if (value == 31 && message->size == sizeof(*scene) && scene->view == 1 &&
            scene->width == 640 && scene->height == 360 && scene->world_to_clip[15] == 1)
            ++sceneCalls;
    }
    return LEGO_CONTINUE;
}

int wmain(int argc, wchar_t **argv) {
    if (argc != 2) return 1;
    const HMODULE module = LoadLibraryW(argv[1]);
    if (!module) return 2;
    const auto init = reinterpret_cast<Init>(GetProcAddress(module, "lego_mod_init_v1"));
    const auto event = reinterpret_cast<Event>(GetProcAddress(module, "lego_mod_event_v1"));
    if (!lego_core_events_register(init, event, 0, nullptr, 0)) return 3;
    lego_core_events_emit(LEGO_READY, 0, nullptr);
    lego_core_events_emit(LEGO_SIMULATION_TICK, 0, nullptr);
    const auto result = reinterpret_cast<uint32_t (__cdecl *)()>(GetProcAddress(module, "compat_result"));
    if (!result || result() != 3) return 4;

    if (!lego_core_events_register(subscribe, third, -1, L"a", 1) ||
        !lego_core_events_register(subscribe, second, 0, L"b", 1) ||
        !lego_core_events_register(subscribe, first, 0, L"a", 1)) return 5;
    if (lego_core_events_emit(LEGO_PRESENT, 0, nullptr) || order != 123) return 6;
    if (!lego_core_events_register(subscribeGameplay, replaceCharacter, 10, L"spawn", 5) ||
        !lego_core_events_register(subscribeGameplay, cancelCutscene, 0, L"scene", 5) ||
        !lego_core_events_register(subscribeGameplay, third, -1, L"last", 4) ||
        !gameplay || gameplay->available_events() != 0) return 7;
    LegoCharacterSpawnV1 spawn{184, 184};
    const LegoMessage birth{"CharacterSpawn", &spawn, sizeof(spawn)};
    if (!lego_core_events_emit(LEGO_BEFORE_CHARACTER_SPAWN, 70, &birth) ||
        spawn.character != 181 || order != 123) return 8;
    LegoCutsceneRequestV1 scene{"Fixture", 70, 1};
    const LegoMessage request{"CutsceneRequest", &scene, sizeof(scene)};
    if (!lego_core_events_emit(LEGO_BEFORE_CUTSCENE, 70, &request) || order != 123) return 9;

    const char *args[]{"Fixture"};
    LegoScriptCallV1 script{"SetState", args, 1};
    const LegoMessage dispatch{"SetState", &script, sizeof(script)};
    if (lego_core_events_emit(LEGO_SCRIPT_DISPATCH, 70, &dispatch) || order != 1233)
        return 10;

    if (const int adapter = lego_core_test_adapter()) {
        printf("Native adapter fixture failed at step %d.\n", adapter);
        return 6 + adapter;
    }
    if (!lego_core_events_register(subscribeRender, renderFixture, 2, L"render", 6))
        return 30;
    float matrix[16]{};
    matrix[15] = 1;
    const LegoPlayerModelV1 player{0, 191, 1, matrix, matrix};
    const LegoMessage model{"clonewars.player.model", const_cast<LegoPlayerModelV1 *>(&player), sizeof(player)};
    if (!lego_core_events_emit(LEGO_BEFORE_PLAYER_MODEL, 70, &model))
        return 31;
    lego_core_scene_draw_v1(31, matrix, 640, 360, 1);
    lego_core_scene_draw_v1(31, nullptr, 640, 360, 1);
    lego_core_scene_draw_v1(31, matrix, 0, 360, 1);
    if (sceneCalls != 1)
        return 32;
    puts("Player-model event and scene-draw ABI passed.");
    puts("Native thiscall menu, pagination, Russian labels, simulation tick and patch protections passed.");
    puts("Re-entrant D3D9 startup and incompatible mod filtering passed.");
    puts("Frozen API v1 message mutation and tick delivery passed. Listener priority and tie order passed.");
    puts("Gameplay callback ABI, short-circuit dispatch and native entry gateway passed.");
    puts("GLB geometry, material, skin mapping, pose and collider metadata passed.");
    return 0;
}
