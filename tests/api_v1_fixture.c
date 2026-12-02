/* Frozen Win32 API v1 fixture. Keep independent of the current SDK header. */
#include <stdint.h>
struct message { const char *topic; void *bytes; uint32_t size; };
struct api { uint32_t version, size; int (__cdecl *send)(const char *, void *, uint32_t); };
static const struct api *core;
static unsigned result;
__declspec(dllexport) unsigned __cdecl lego_mod_init_v1(const struct api *value) {
    if (!value || value->version != 1 || value->size < 12) return 0;
    core = value;
    return 1 | 128 | 256;
}
__declspec(dllexport) int __cdecl lego_mod_event_v1(unsigned kind, uintptr_t value, const struct message *m) {
    (void)value;
    if (kind == 1) {
        unsigned word = 0;
        if (core->send("compat", &word, sizeof word) && word == 73) result |= 1;
    } else if (kind == 128 && m && m->size == 4) {
        *(unsigned *)m->bytes = 73;
        return 1;
    } else if (kind == 256) result |= 2;
    return 0;
}
__declspec(dllexport) unsigned __cdecl compat_result(void) { return result; }
