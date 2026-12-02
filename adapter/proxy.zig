const std = @import("std");
pub const platform = @import("win32.zig");
pub const safety = @import("safety.zig");
const win = platform;
extern "kernel32" fn GetEnvironmentVariableA([*:0]const u8, [*]u8, u32) callconv(.winapi) u32;
extern "kernel32" fn GetPrivateProfileIntW([*:0]const u16, [*:0]const u16, i32, [*:0]const u16) callconv(.winapi) u32;
var profile: [260]u8 = @splat(0);
const FolderPath = *const fn (usize, i32, usize, u32, [*:0]u8) callconv(.winapi) i32;
var original_folder: FolderPath = undefined;
fn wide(comptime value: []const u8) *const [std.unicode.calcUtf16LeLen(value) catch unreachable:0]u16 {
    return std.unicode.utf8ToUtf16LeStringLiteral(value);
}
fn folderPath(owner: usize, folder: i32, token: usize, flags: u32, path: [*:0]u8) callconv(.winapi) i32 {
    if (folder & 0xff == 0x1a and profile[0] != 0) {
        const length = std.mem.indexOfScalar(u8, &profile, 0).?;
        @memcpy(path[0 .. length + 1], profile[0 .. length + 1]);
        return 0;
    }
    return original_folder(owner, folder, token, flags, path);
}
pub const multiplayer_library = "clonewars-camera.dll";
pub fn supported() bool {
    const base = win.GetModuleHandleA(null);
    if (base != 0x400000) return false;
    const headers = base + win.load(u32, base + 0x3c);
    return win.load(u32, headers + 8) == 0x4d5abe1c and win.load(u16, headers + 4) == 0x14c;
}
pub fn prepareMultiplayer() void {
    win.store(i32, 0xf92280, 1);
    const address: usize = 0x63d633;
    const expected = "\x3b\x05\x04\xf0\xfd\x00";
    const primary = "\x83\xf8\x01\x90\x90\x90";
    var protection: u32 = 0;
    if (std.mem.eql(u8, @as([*]const u8, @ptrFromInt(address))[0..6], expected) and win.VirtualProtect(address, 6, 0x40, &protection) != 0) {
        // Each network instance binds player one's devices instead of using the native instance counter.
        @memcpy(@as([*]u8, @ptrFromInt(address))[0..6], primary);
        _ = win.FlushInstructionCache(win.GetCurrentProcess(), address, 6);
        _ = win.VirtualProtect(address, 6, protection, &protection);
    }
    const length = GetEnvironmentVariableA("CLONEWARS_PROFILE", &profile, profile.len);
    if (length >= profile.len) profile[0] = 0;
    if (profile[0] != 0) {
        const entry: *usize = @ptrFromInt(0xabf25c);
        original_folder = @ptrFromInt(entry.*);
        var old: u32 = 0;
        if (win.VirtualProtect(@intFromPtr(entry), 4, 4, &old) != 0) {
            _ = @atomicRmw(usize, entry, .Xchg, @intFromPtr(&folderPath), .seq_cst);
            _ = win.VirtualProtect(@intFromPtr(entry), 4, old, &old);
        }
    }
}
const Parameters = extern struct {
    back_width: u32,
    back_height: u32,
    back_format: u32,
    back_count: u32,
    multisample: u32,
    quality: u32,
    swap_effect: u32,
    window: usize,
    windowed: i32,
    auto_depth: i32,
    depth_format: u32,
    flags: u32,
    fullscreen_refresh: u32,
    interval: u32,
};
const CreateDevice = *const fn (usize, u32, u32, usize, u32, *Parameters, *usize) callconv(.winapi) i32;
var original_create: CreateDevice = undefined;
fn createDevice(api: usize, adapter: u32, kind: u32, window: usize, flags: u32, parameters: *Parameters, device: *usize) callconv(.winapi) i32 {
    parameters.windowed = 1;
    parameters.fullscreen_refresh = 0;
    win.store(i32, 0xf92730, 1);
    return original_create(api, adapter, kind, window, flags, parameters, device);
}
pub fn backgroundDevice(api: usize, config: [*:0]const u16) void {
    if (api == 0) return;
    var value: [8]u8 = @splat(0);
    var windowed = GetEnvironmentVariableA("CLONEWARS_BACKGROUND_CAPTURE", &value, value.len) == 1 and value[0] == '1';
    windowed = windowed or GetPrivateProfileIntW(wide("Display"), wide("Windowed"), -1, config) == 1;
    if (!windowed) return;
    const slot: *usize = @ptrFromInt(win.load(usize, api) + 16 * 4);
    if (slot.* == @intFromPtr(&createDevice)) return;
    var old: u32 = 0;
    if (win.VirtualProtect(@intFromPtr(slot), 4, 4, &old) == 0) return;
    original_create = @ptrFromInt(slot.*);
    slot.* = @intFromPtr(&createDevice);
    _ = win.VirtualProtect(@intFromPtr(slot), 4, old, &old);
}

var notify_solo_tick: *const fn () callconv(.c) void = undefined;
fn soloTick(flow: usize) callconv(.{ .x86_thiscall = .{} }) void {
    const native: *const @TypeOf(soloTick) = @ptrFromInt(0x889640);
    native(flow);
    notify_solo_tick();
}
pub fn installSoloTick(callback: *const fn () callconv(.c) void) void {
    const site: usize = 0x889fa0;
    const bytes: [*]u8 = @ptrFromInt(site);
    if (bytes[0] != 0xe8 or std.mem.readInt(u32, bytes[1..5], .little) != @as(u32, 0x889640) -% @as(u32, site + 5)) return;
    var old: u32 = 0;
    if (win.VirtualProtect(site, 5, 0x40, &old) == 0) return;
    notify_solo_tick = callback;
    std.mem.writeInt(u32, bytes[1..5], @intFromPtr(&soloTick) -% (site + 5), .little);
    _ = win.FlushInstructionCache(win.GetCurrentProcess(), site, 5);
    _ = win.VirtualProtect(site, 5, old, &old);
}

pub fn observedLevel() i32 {
    var cache: win.AccessCache = .{};
    const world = win.load(usize, 0xfb4a20);
    var level: i32 = -1;
    if (world != 0 and cache.accessible(world, 0x224, false)) {
        const definition = win.load(usize, world + 0x220);
        if (definition != 0 and cache.accessible(definition, 0x96, false)) level = win.load(i16, definition + 0x94);
    }
    return level;
}
pub fn observedClock() u32 {
    return win.load(u32, 0xfb4b6c);
}

pub const mod_menu = @import("mod_menu.zig");
