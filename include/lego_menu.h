/* Win32 x86 optional menu export from a mod DLL or legacy MenuLibrary. A provider and its labels must
   remain valid for the game session. Row 0 names the page; rows 1..5 are
   controls. Return NULL to hide a row. activate=1 is a game selection.
   language: 0 English, 1 Russian UTF-8, 2 Russian Windows-1251. */
#pragma once
#include <stdint.h>
#include <wchar.h>
typedef const char *(__cdecl *LegoMenuPage)(uint32_t row, uint32_t activate, uint32_t language);
typedef int (__cdecl *LegoRegisterPage)(LegoMenuPage page);
#ifdef __cplusplus
extern "C"
#endif
__declspec(dllexport) int __cdecl lego_menu_init_v1(const wchar_t *config, LegoRegisterPage add);
