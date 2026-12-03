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

static unsigned order;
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
    if (const int adapter = lego_core_test_adapter()) {
        printf("Native adapter fixture failed at step %d.\n", adapter);
        return 6 + adapter;
    }
    puts("Native thiscall menu, pagination, Russian labels, simulation tick and patch protections passed.");
    puts("Re-entrant D3D9 startup and incompatible mod filtering passed.");
    puts("Frozen API v1 message mutation and tick delivery passed. Listener priority and tie order passed.");
    puts("GLB geometry, material, skin mapping, pose and collider metadata passed.");
    return 0;
}
