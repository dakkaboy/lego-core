#include <windows.h>
#include <filesystem>
#include <string>
#include <vector>

namespace {
enum Id { Multiplayer = 100, Mode, Generation, Save, Cancel };
std::filesystem::path config;
bool russian;
HFONT font;
const wchar_t *text(const wchar_t *en, const wchar_t *ru) { return russian ? ru : en; }
HWND control(HWND parent, const wchar_t *type, const wchar_t *title, DWORD style, int x, int y, int w, int h,
             int id) {
    HWND child = CreateWindowExW(0, type, title, WS_CHILD | WS_VISIBLE | style, x, y, w, h, parent,
                                 reinterpret_cast<HMENU>(static_cast<INT_PTR>(id)), GetModuleHandleW(nullptr),
                                 nullptr);
    SendMessageW(child, WM_SETFONT, reinterpret_cast<WPARAM>(font), TRUE);
    return child;
}
std::wstring modReport(const wchar_t *name) {
    auto report = config.parent_path() / name;
    std::vector<wchar_t> sections(32768);
    GetPrivateProfileSectionNamesW(sections.data(), static_cast<DWORD>(sections.size()), report.c_str());
    std::wstring result;
    for (auto section=sections.data(); *section; section+=wcslen(section)+1) {
        auto field=[&](const wchar_t *key) {
            wchar_t value[256]{};
            GetPrivateProfileStringW(section,key,L"?",value,256,report.c_str());
            return std::wstring(value);
        };
        auto status=field(L"Status");
        struct Reason {const wchar_t *code,*en,*ru;};
        static const Reason reasons[]={
            {L"ready",L"ready",L"готов к загрузке"},
            {L"missing-dependency",L"requires",L"нужен мод"},{L"dependency-version",L"requires version",L"нужна версия"},
            {L"dependency-unavailable",L"dependency unavailable",L"зависимость недоступна"},{L"dependency-cycle",L"dependency cycle",L"цикл зависимостей"},
            {L"conflict",L"conflicts with",L"конфликт с"},{L"exclusive-hook",L"exclusive hook conflict",L"конфликт перехвата"},
            {L"duplicate-id",L"duplicate ID",L"повтор идентификатора"},{L"invalid-manifest",L"invalid manifest",L"ошибка манифеста"},
            {L"loaded",L"loaded",L"загружен"},{L"loaded-legacy",L"loaded (legacy)",L"загружен (старый формат)"},
            {L"missing-dll",L"DLL missing",L"отсутствует DLL"},{L"disabled",L"disabled",L"выключен"},
            {L"unsupported-api",L"requires API ",L"требуется API "},{L"missing-worker",L"graphics worker missing",L"отсутствует графический процесс"},
            {L"missing-entry",L"entry point missing",L"отсутствует точка входа"},{L"duplicate-provider",L"provider already loaded",L"провайдер уже загружен"},
            {L"load-failed",L"DLL load failed",L"ошибка загрузки DLL"},{L"init-failed",L"initialization failed",L"сбой инициализации"},
            {L"invalid-library",L"invalid library name",L"некорректное имя DLL"},{L"unknown-type",L"unknown mod type",L"неизвестный тип мода"}};
        for(auto &reason:reasons) if(status==reason.code) {
            status=text(reason.en,reason.ru);
            if(wcscmp(reason.code,L"unsupported-api")==0) status+=field(L"Api");
            break;
        }
        auto detail=field(L"Detail");
        if(detail!=L"?" && !detail.empty()) status+=L" "+detail;
        result+=field(L"Id")+L" "+field(L"Version")+L" — "+status+L"\r\n";
    }
    return result.empty()?text(L"No recorded mods.",L"Записей о модах пока нет."):result;
}
std::wstring previewMods() {
    HMODULE core=LoadLibraryW((config.parent_path()/L"d3d9.dll").c_str());
    auto preview=core?reinterpret_cast<void(__cdecl*)()>(GetProcAddress(core,"lego_core_preview_v1")):nullptr;
    if(preview) preview();
    if(core) FreeLibrary(core);
    return preview?modReport(L"lego-core-preview.ini"):text(L"Preview unavailable",L"Предварительная проверка недоступна");
}
bool writeSettings(HWND window) {
    wchar_t temporary[MAX_PATH]{};
    if (!GetTempFileNameW(config.parent_path().c_str(), L"lgc", 0, temporary))
        return false;
    bool ok = true;
    if (GetFileAttributesW(config.c_str()) != INVALID_FILE_ATTRIBUTES)
        ok = CopyFileW(config.c_str(), temporary, FALSE) != FALSE;
    const auto selected = SendDlgItemMessageW(window, Mode, CB_GETCURSEL, 0, 0);
    if (ok)
        ok = WritePrivateProfileStringW(L"Mods", L"Multiplayer",
                                        IsDlgButtonChecked(window, Multiplayer) == BST_CHECKED ? L"1" : L"0",
                                        temporary) != FALSE;
    if (ok)
        ok = WritePrivateProfileStringW(L"Graphics", L"Mode", selected == 1 ? L"DLAA" : L"Off", temporary) !=
             FALSE;
    if (ok)
        ok = WritePrivateProfileStringW(
                 L"Graphics", L"FrameGeneration",
                 selected == 1 && IsDlgButtonChecked(window, Generation) == BST_CHECKED ? L"2" : L"0",
                 temporary) != FALSE;
    WritePrivateProfileStringW(nullptr, nullptr, nullptr, temporary);
    if (ok)
        ok = MoveFileExW(temporary, config.c_str(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) !=
             FALSE;
    if (!ok)
        DeleteFileW(temporary);
    return ok;
}
void update(HWND window) {
    bool enabled = SendDlgItemMessageW(window, Mode, CB_GETCURSEL, 0, 0) == 1;
    EnableWindow(GetDlgItem(window, Generation), enabled);
}
LRESULT CALLBACK procedure(HWND window, UINT message, WPARAM wp, LPARAM lp) {
    switch (message) {
    case WM_CREATE: {
        NONCLIENTMETRICSW metrics{sizeof(metrics)};
        SystemParametersInfoW(SPI_GETNONCLIENTMETRICS, sizeof(metrics), &metrics, 0);
        font = CreateFontIndirectW(&metrics.lfMessageFont);
        control(window, L"BUTTON", text(L"Enable multiplayer", L"Включить мультиплеер"),
                BS_AUTOCHECKBOX | WS_TABSTOP, 18, 16, 325, 24, Multiplayer);
        CheckDlgButton(window, Multiplayer,
                       GetPrivateProfileIntW(L"Mods", L"Multiplayer", 1, config.c_str()) ? BST_CHECKED
                                                                                         : BST_UNCHECKED);
        control(window, L"STATIC", text(L"Anti-aliasing", L"Сглаживание"), 0, 18, 59, 135, 22, 0);
        auto mode = control(window, L"COMBOBOX", L"", CBS_DROPDOWNLIST | WS_TABSTOP, 158, 55, 180, 90, Mode);
        SendMessageW(mode, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(text(L"Game default", L"Как в игре")));
        SendMessageW(mode, CB_ADDSTRING, 0, reinterpret_cast<LPARAM>(L"NVIDIA DLAA"));
        wchar_t value[32]{};
        GetPrivateProfileStringW(L"Graphics", L"Mode", L"Off", value, 32, config.c_str());
        SendMessageW(mode, CB_SETCURSEL, _wcsicmp(value, L"DLAA") == 0 ? 1 : 0, 0);
        control(window, L"BUTTON", text(L"Frame generation 2×", L"Генерация кадров 2×"),
                BS_AUTOCHECKBOX | WS_TABSTOP, 18, 96, 320, 24, Generation);
        CheckDlgButton(window, Generation,
                       GetPrivateProfileIntW(L"Graphics", L"FrameGeneration", 0, config.c_str()) == 2
                           ? BST_CHECKED
                           : BST_UNCHECKED);
        control(window, L"STATIC",
                text(L"Changes apply the next time the game starts.",
                     L"Настройки применятся при следующем запуске игры."),
                0, 18, 137, 330, 38, 0);
        control(window, L"BUTTON", text(L"Save", L"Сохранить"), BS_DEFPUSHBUTTON | WS_TABSTOP, 150, 435, 90,
                29, Save);
        control(window, L"BUTTON", text(L"Cancel", L"Отмена"), WS_TABSTOP, 248, 435, 90, 29, Cancel);
        control(window,L"STATIC",text(L"Installed mods (saved settings)",L"Моды при сохранённых настройках"),0,18,180,326,22,0);
        control(window,L"EDIT",previewMods().c_str(),ES_MULTILINE|ES_READONLY|WS_VSCROLL,18,205,326,90,0);
        control(window,L"STATIC",text(L"Last game startup",L"Последний запуск игры"),0,18,307,326,22,0);
        control(window,L"EDIT",modReport(L"lego-core-status.ini").c_str(),ES_MULTILINE|ES_READONLY|WS_VSCROLL,18,330,326,93,0);
        update(window);
        return 0;
    }
    case WM_COMMAND:
        if (LOWORD(wp) == Mode && HIWORD(wp) == CBN_SELCHANGE) {
            update(window);
            return 0;
        }
        if (LOWORD(wp) == Save) {
            if (!writeSettings(window)) {
                MessageBoxW(window,
                            text(L"Could not save lego-core.ini.", L"Не удалось сохранить lego-core.ini."),
                            L"LEGO Core", MB_ICONERROR);
                return 0;
            }
            DestroyWindow(window);
            return 0;
        }
        if (LOWORD(wp) == Cancel) {
            DestroyWindow(window);
            return 0;
        }
        break;
    case WM_DESTROY:
        if (font)
            DeleteObject(font);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(window, message, wp, lp);
}
} // namespace
int WINAPI wWinMain(HINSTANCE instance, HINSTANCE, PWSTR, int show) {
    wchar_t path[MAX_PATH]{};
    DWORD len = GetModuleFileNameW(nullptr, path, MAX_PATH);
    if (!len || len >= MAX_PATH)
        return 1;
    config = std::filesystem::path(path).parent_path() / L"lego-core.ini";
    russian = PRIMARYLANGID(GetUserDefaultUILanguage()) == LANG_RUSSIAN;
    WNDCLASSW cls{};
    cls.hInstance = instance;
    cls.lpfnWndProc = procedure;
    cls.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    cls.hbrBackground = reinterpret_cast<HBRUSH>(COLOR_BTNFACE + 1);
    cls.lpszClassName = L"LegoCoreSettings";
    if (!RegisterClassW(&cls))
        return 1;
    constexpr DWORD style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
    RECT rect{0, 0, 358, 480};
    AdjustWindowRectEx(&rect, style, FALSE, WS_EX_CONTROLPARENT);
    auto window = CreateWindowExW(WS_EX_CONTROLPARENT, cls.lpszClassName,
                                  text(L"LEGO Core settings", L"Настройки LEGO Core"), style, CW_USEDEFAULT,
                                  CW_USEDEFAULT, rect.right - rect.left, rect.bottom - rect.top, nullptr,
                                  nullptr, instance, nullptr);
    if (!window)
        return 1;
    ShowWindow(window, show);
    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        if (!IsDialogMessageW(window, &msg)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    return static_cast<int>(msg.wParam);
}
