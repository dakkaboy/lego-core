const events = @import("events.zig");
const std = @import("std");
const win = game.platform;
const game = @import("game_adapter");
pub const panic = game.safety.panic;
export var clonewars_zig_safety_address: usize = 0;
export var clonewars_zig_safety_message: [256]u8 = @splat(0);
extern "kernel32" fn GetSystemDirectoryW([*]u16, u32) callconv(.winapi) u32;
extern "kernel32" fn GetModuleFileNameW(usize, [*]u16, u32) callconv(.winapi) u32;
extern "kernel32" fn GetProcAddress(usize, [*:0]const u8) callconv(.winapi) usize;
extern "kernel32" fn InitOnceExecuteOnce(*usize, *const fn (*usize, usize, usize) callconv(.winapi) i32, usize, usize) callconv(.winapi) i32;
extern "kernel32" fn GetPrivateProfileStringW([*:0]const u16, [*:0]const u16, [*:0]const u16, [*]u16, u32, [*:0]const u16) callconv(.winapi) u32;
extern "kernel32" fn CompareStringOrdinal([*]const u16, i32, [*]const u16, i32, i32) callconv(.winapi) i32;
extern "kernel32" fn GetFileAttributesW([*:0]const u16) callconv(.winapi) u32;
extern "kernel32" fn GetPrivateProfileIntW([*:0]const u16, [*:0]const u16, i32, [*:0]const u16) callconv(.winapi) u32;
extern "kernel32" fn DisableThreadLibraryCalls(usize) callconv(.winapi) i32;
var real_d3d9: usize = 0;
var proxy_module: usize = 0;
var once: usize = 0;
var prepared: usize = 0;
var multiplayer_active: bool = false;
const AttachGraphics = *const fn (usize, [*:0]const u16) callconv(.c) i32;
var attach_graphics: ?AttachGraphics = null;
var graphics_worker: [260]u16 = @splat(0);
fn wide(comptime value: []const u8) *const [std.unicode.calcUtf16LeLen(value) catch unreachable:0]u16 {
    return std.unicode.utf8ToUtf16LeStringLiteral(value);
}
fn loadReal(_: *usize, _: usize, _: usize) callconv(.winapi) i32 {
    var path: [260]u16 = undefined;
    const length = GetSystemDirectoryW(&path, path.len);
    if (length == 0 or length + 10 >= path.len) return 0;
    const filename = wide("\\d3d9.dll");
    @memcpy(path[length .. length + filename.len + 1], filename[0 .. filename.len + 1]);
    real_d3d9 = win.LoadLibraryW(@ptrCast(&path));
    return @intFromBool(real_d3d9 != 0);
}
fn resolve(comptime Function: type, name: [*:0]const u8) ?Function {
    if (InitOnceExecuteOnce(&once, loadReal, 0, 0) == 0) return null;
    const address = GetProcAddress(real_d3d9, name);
    return if (address != 0) @ptrFromInt(address) else null;
}
fn adjacent(path: *[260]u16, comptime filename: []const u8) bool {
    path.* = @splat(0);
    _ = GetModuleFileNameW(proxy_module, path, path.len);
    const end = std.mem.indexOfScalar(u16, path, 0) orelse return false;
    const separator = std.mem.lastIndexOfScalar(u16, path[0..end], '\\') orelse return false;
    const text = wide(filename);
    if (separator + 2 + text.len > path.len) return false;
    @memcpy(path[separator + 1 .. separator + 2 + text.len], text[0 .. text.len + 1]);
    return true;
}
const FindData = extern struct {
    attributes: u32,
    times: [6]u32,
    size: [2]u32,
    reserved: [2]u32,
    name: [260]u16,
    alternate: [14]u16,
};
extern "kernel32" fn FindFirstFileW([*:0]const u16, *FindData) callconv(.winapi) usize;
extern "kernel32" fn FindNextFileW(usize, *FindData) callconv(.winapi) i32;
extern "kernel32" fn FindClose(usize) callconv(.winapi) i32;
fn child(out: *[260]u16, parent: []const u16, name: []const u16) bool {
    if (name.len == 0 or std.mem.indexOfAny(u16, name, wide("\\/:")) != null) return false;
    const slash: usize = @intFromBool(parent[parent.len - 1] != '\\');
    const start = parent.len + slash;
    if (start + name.len >= out.len) return false;
    @memcpy(out[0..parent.len], parent);
    if (slash != 0) out[parent.len] = '\\';
    @memcpy(out[start..][0..name.len], name);
    out[start + name.len] = 0;
    return true;
}
extern "kernel32" fn WritePrivateProfileStringW([*:0]const u16, [*:0]const u16, [*:0]const u16, [*:0]const u16) callconv(.winapi) i32;
extern "kernel32" fn MoveFileExW([*:0]const u16, [*:0]const u16, u32) callconv(.winapi) i32;
extern "kernel32" fn GetTempFileNameW([*:0]const u16, [*:0]const u16, u32, [*]u16) callconv(.winapi) u32;
var report: [260]u16 = @splat(0);
fn field(section: [*:0]const u16, key: [*:0]const u16, value: [*:0]const u16) void {
    if (report[0] != 0) _ = WritePrivateProfileStringW(section, key, value, @ptrCast(&report));
}
const Candidate = struct {
    folder: [260]u16,
    id: [128]u16,
    version: [64]u16,
    requires: [512]u16,
    conflicts: [512]u16,
    hooks: [512]u16,
    active: bool,
    blocked: ?[*:0]const u16 = null,
    detail: [512]u16 = @splat(0),
    state: enum { pending, visiting, loaded, failed } = .pending,
    fn section(self: *const Candidate) [*:0]const u16 {
        const path = std.mem.sliceTo(&self.folder, 0);
        const base = std.mem.lastIndexOfScalar(u16, path, '\\').?;
        return @ptrCast(path[base + 1 ..].ptr);
    }
    fn reject(self: *Candidate, reason: [*:0]const u16, detail: []const u16) void {
        if (self.blocked != null) return;
        self.blocked = reason;
        @memcpy(self.detail[0..detail.len], detail);
    }
};
var candidates: [256]Candidate = undefined;
var candidate_count: usize = 0;
var preview = false;
fn readField(out: []u16, key: [*:0]const u16, fallback: [*:0]const u16, manifest: [*:0]const u16) bool {
    return GetPrivateProfileStringW(wide("Mod"), key, fallback, out.ptr, @intCast(out.len), manifest) < out.len - 1;
}
fn discover(folder: *const [260]u16, config: [*:0]const u16) void {
    @setEvalBranchQuota(10000);
    var file: [260]u16 = undefined;
    if (!child(&file, std.mem.sliceTo(folder, 0), wide("mod.ini")) or GetFileAttributesW(@ptrCast(&file)) == 0xffffffff) return;
    const manifest: [*:0]const u16 = @ptrCast(&file);
    if (candidate_count == candidates.len) {
        const path = std.mem.sliceTo(folder, 0);
        const base = std.mem.lastIndexOfScalar(u16, path, '\\').?;
        field(@ptrCast(path[base + 1 ..].ptr), wide("Status"), wide("capacity"));
        return;
    }
    const c = &candidates[candidate_count];
    candidate_count += 1;
    c.* = std.mem.zeroes(Candidate);
    c.folder = folder.*;
    if (!readField(&c.id, wide("Id"), c.section(), manifest) or !readField(&c.version, wide("Version"), wide("?"), manifest) or
        !readField(&c.requires, wide("Requires"), wide(""), manifest) or !readField(&c.conflicts, wide("Conflicts"), wide(""), manifest) or
        !readField(&c.hooks, wide("ExclusiveHooks"), wide(""), manifest)) c.reject(wide("invalid-manifest"), &.{});
    var kind: [32]u16 = undefined;
    _ = readField(&kind, wide("Type"), wide("Native"), manifest);
    c.active = GetPrivateProfileIntW(wide("Mod"), wide("Enabled"), 1, manifest) != 0;
    if (eq(std.mem.sliceTo(&kind, 0), wide("Multiplayer"))) c.active = c.active and GetPrivateProfileIntW(wide("Mods"), wide("Multiplayer"), 1, config) != 0;
    if (eq(std.mem.sliceTo(&kind, 0), wide("Graphics"))) {
        var mode: [32]u16 = undefined;
        c.active = c.active and GetPrivateProfileStringW(wide("Graphics"), wide("Mode"), wide("Off"), &mode, mode.len, config) == 4 and CompareStringOrdinal(&mode, 4, wide("DLAA"), 4, 1) == 2;
    }
}
fn eq(a: []const u16, b: []const u16) bool {
    return std.mem.eql(u16, a, b);
}
fn tokens(list: []const u16) std.mem.TokenIterator(u16, .any) {
    return std.mem.tokenizeAny(u16, list, wide(", \t"));
}
fn contains(list: []const u16, item: []const u16) bool {
    var it = tokens(list);
    while (it.next()) |v| if (eq(v, item)) return true;
    return false;
}
fn conflicts() void {
    for (candidates[0..candidate_count], 0..) |*a, i| {
        if (!a.active) continue;
        for (candidates[i + 1 .. candidate_count]) |*b| {
            if (!b.active) continue;
            const aid = std.mem.sliceTo(&a.id, 0);
            const bid = std.mem.sliceTo(&b.id, 0);
            var reason: ?[*:0]const u16 = null;
            if (eq(aid, bid)) reason = wide("duplicate-id") else if (contains(std.mem.sliceTo(&a.conflicts, 0), bid) or contains(std.mem.sliceTo(&b.conflicts, 0), aid)) reason = wide("conflict");
            if (reason) |r| {
                a.reject(r, bid);
                b.reject(r, aid);
                continue;
            }
            var hooks = tokens(std.mem.sliceTo(&a.hooks, 0));
            while (hooks.next()) |h| if (contains(std.mem.sliceTo(&b.hooks, 0), h)) {
                a.reject(wide("exclusive-hook"), h);
                b.reject(wide("exclusive-hook"), h);
                break;
            };
        }
    }
}
fn activate(c: *Candidate, config: [*:0]const u16) bool {
    switch (c.state) {
        .loaded => return true,
        .failed => return false,
        .visiting => {
            c.reject(wide("dependency-cycle"), std.mem.sliceTo(&c.id, 0));
            return false;
        },
        .pending => {},
    }
    c.state = .visiting;
    if (!c.active) c.reject(wide("disabled"), &.{});
    if (c.blocked == null) {
        var deps = tokens(std.mem.sliceTo(&c.requires, 0));
        while (deps.next()) |dep| {
            const split = std.mem.indexOfScalar(u16, dep, '@') orelse dep.len;
            const id = dep[0..split];
            var found = false;
            for (candidates[0..candidate_count]) |*other| {
                if (!other.active or !eq(id, std.mem.sliceTo(&other.id, 0))) continue;
                found = true;
                if (split < dep.len and !eq(dep[split + 1 ..], std.mem.sliceTo(&other.version, 0))) c.reject(wide("dependency-version"), dep) else if (!activate(other, config)) c.reject(wide("dependency-unavailable"), dep);
                break;
            }
            if (!found) c.reject(wide("missing-dependency"), dep);
            if (c.blocked != null) break;
        }
    }
    if (c.blocked) |reason| {
        field(c.section(), wide("Id"), @ptrCast(&c.id));
        field(c.section(), wide("Version"), @ptrCast(&c.version));
        field(c.section(), wide("Status"), reason);
        field(c.section(), wide("Detail"), @ptrCast(&c.detail));
        c.state = .failed;
        return false;
    }
    c.state = if (loadMod(std.mem.sliceTo(&c.folder, 0), config)) .loaded else .failed;
    return c.state == .loaded;
}
fn loadMod(folder: []const u16, config: [*:0]const u16) bool {
    @setEvalBranchQuota(10000);
    var manifest: [260]u16 = undefined;
    if (!child(&manifest, folder, wide("mod.ini"))) return false;
    if (GetFileAttributesW(@ptrCast(&manifest)) == 0xffffffff) return false;
    const base = std.mem.lastIndexOfScalar(u16, folder, '\\') orelse return false;
    const section: [*:0]const u16 = @ptrCast(folder[base + 1 ..].ptr);
    var id: [128]u16 = undefined;
    var version: [64]u16 = undefined;
    var required: [32]u16 = undefined;
    _ = GetPrivateProfileStringW(wide("Mod"), wide("Id"), section, &id, id.len, @ptrCast(&manifest));
    _ = GetPrivateProfileStringW(wide("Mod"), wide("Version"), wide("?"), &version, version.len, @ptrCast(&manifest));
    const api_len = GetPrivateProfileStringW(wide("Mod"), wide("Api"), wide("1"), &required, required.len, @ptrCast(&manifest));
    field(section, wide("Id"), @ptrCast(&id));
    field(section, wide("Version"), @ptrCast(&version));
    field(section, wide("Api"), @ptrCast(&required));
    var status: [*:0]const u16 = wide("invalid-library");
    defer field(section, wide("Status"), status);
    if (api_len != 1 or required[0] != '1') {
        status = wide("unsupported-api");
        return false;
    }
    if (GetPrivateProfileIntW(wide("Mod"), wide("Enabled"), 1, @ptrCast(&manifest)) == 0) {
        status = wide("disabled");
        return false;
    }
    var name: [260]u16 = undefined;
    const len = GetPrivateProfileStringW(wide("Mod"), wide("Library"), wide(""), &name, name.len, @ptrCast(&manifest));
    var library: [260]u16 = undefined;
    if (len < 5 or len >= name.len - 1 or CompareStringOrdinal(name[len - 4 ..].ptr, 4, wide(".dll"), 4, 1) != 2 or !child(&library, folder, name[0..len])) return false;
    if (GetFileAttributesW(@ptrCast(&library)) == 0xffffffff) {
        status = wide("missing-dll");
        return false;
    }
    status = wide("load-failed");
    var kind: [32]u16 = undefined;
    const n = GetPrivateProfileStringW(wide("Mod"), wide("Type"), wide("Native"), &kind, kind.len, @ptrCast(&manifest));
    if (std.mem.eql(u16, kind[0..n], wide("Multiplayer"))) {
        if (multiplayer_active) {
            status = wide("duplicate-provider");
            return false;
        }
        if (GetPrivateProfileIntW(wide("Mods"), wide("Multiplayer"), 1, config) == 0) {
            status = wide("disabled");
            return false;
        }
        if (preview) {
            status = wide("ready");
            return true;
        }
        game.prepareMultiplayer();
        multiplayer_active = win.LoadLibraryW(@ptrCast(&library)) != 0;
        if (multiplayer_active) status = wide("loaded");
    } else if (std.mem.eql(u16, kind[0..n], wide("Graphics"))) {
        var mode: [32]u16 = undefined;
        if (attach_graphics != null) {
            status = wide("duplicate-provider");
            return false;
        }
        if (GetPrivateProfileStringW(wide("Graphics"), wide("Mode"), wide("Off"), &mode, mode.len, config) != 4 or CompareStringOrdinal(&mode, 4, wide("DLAA"), 4, 1) != 2) {
            status = wide("disabled");
            return false;
        }
        if (!child(&graphics_worker, folder, wide("lego-dlaa-gpu.exe")) or GetFileAttributesW(@ptrCast(&graphics_worker)) == 0xffffffff) {
            status = wide("missing-worker");
            return false;
        }
        if (preview) {
            status = wide("ready");
            return true;
        }
        const module = win.LoadLibraryW(@ptrCast(&library));
        if (module == 0) return false;
        const attach = GetProcAddress(module, "lego_graphics_attach");
        if (attach != 0) {
            attach_graphics = @ptrFromInt(attach);
            status = wide("loaded");
        } else {
            status = wide("missing-entry");
            _ = win.FreeLibrary(module);
        }
    } else if (std.mem.eql(u16, kind[0..n], wide("Native"))) {
        if (preview) {
            status = wide("ready");
            return true;
        }
        const module = win.LoadLibraryW(@ptrCast(&library));
        if (module == 0) return false;
        const init = GetProcAddress(module, "lego_mod_init_v1");
        const event = GetProcAddress(module, "lego_mod_event_v1");
        if (init == 0 and event == 0) {
            status = wide("loaded-legacy");
            return true;
        }
        if (events.register(init, event, @bitCast(GetPrivateProfileIntW(wide("Mod"), wide("Priority"), 0, @ptrCast(&manifest))), folder[base + 1 ..])) {
            status = wide("loaded");
        } else {
            status = wide("init-failed");
            _ = win.FreeLibrary(module);
        }
    } else status = wide("unknown-type");
    return eq(std.mem.span(status), wide("loaded"));
}
fn loadMenu(c: *Candidate, config: [*:0]const u16) void {
    var manifest: [260]u16 = undefined;
    const folder = std.mem.sliceTo(&c.folder, 0);
    if (!child(&manifest, folder, wide("mod.ini"))) return;
    if (c.state != .loaded) {
        var kind: [32]u16 = undefined;
        _ = readField(&kind, wide("Type"), wide("Native"), @ptrCast(&manifest));
        if (c.active or !eq(std.mem.sliceTo(&kind, 0), wide("Graphics")) or GetPrivateProfileIntW(wide("Mod"), wide("Enabled"), 1, @ptrCast(&manifest)) == 0) return;
        var api: [8]u16 = undefined;
        _ = readField(&api, wide("Api"), wide("1"), @ptrCast(&manifest));
        if (!eq(std.mem.sliceTo(&api, 0), wide("1")) or c.requires[0] != 0 or c.conflicts[0] != 0 or c.hooks[0] != 0) return;
    }
    var name: [260]u16 = undefined;
    if (!readField(&name, wide("MenuLibrary"), wide(""), @ptrCast(&manifest))) return;
    const file = std.mem.sliceTo(&name, 0);
    if (!std.mem.endsWith(u16, file, wide(".dll"))) return;
    var path: [260]u16 = undefined;
    if (!child(&path, folder, file)) return;
    const module = win.LoadLibraryW(@ptrCast(&path));
    if (module == 0) return;
    const address = GetProcAddress(module, "lego_menu_init_v1");
    if (address != 0 and game.mod_menu.loadProvider(address, config)) return;
    _ = win.FreeLibrary(module);
}
pub export fn lego_menu_initialized_v1(self: usize) callconv(.c) void {
    game.mod_menu.initialized(self);
}
pub export fn lego_menu_configured_v1(self: usize) callconv(.c) void {
    game.mod_menu.configured(self);
}
pub export fn lego_menu_selected_v1(self: usize, item: usize) callconv(.c) i32 {
    return game.mod_menu.selected(self, item);
}
fn prepare(_: *usize, _: usize, _: usize) callconv(.winapi) i32 {
    if (!preview and !game.supported()) return 1;
    var path: [260]u16 = undefined;
    if (!adjacent(&path, "lego-core.ini")) return 1;
    var directory: [260]u16 = undefined;
    var destination: [260]u16 = undefined;
    if (adjacent(&directory, "") and (if (preview) adjacent(&destination, "lego-core-preview.ini") else adjacent(&destination, "lego-core-status.ini")))
        _ = GetTempFileNameW(@ptrCast(&directory), wide("lcs"), 0, &report);
    defer {
        if (report[0] != 0) _ = MoveFileExW(@ptrCast(&report), @ptrCast(&destination), 1);
    }
    var pattern: [260]u16 = undefined;
    if (!adjacent(&pattern, "mods\\*")) return 1;
    const prefix = std.mem.indexOfScalar(u16, &pattern, '*') orelse return 1;
    var entry: FindData = undefined;
    const search = FindFirstFileW(@ptrCast(&pattern), &entry);
    if (search == std.math.maxInt(usize)) return 1;
    defer _ = FindClose(search);
    while (true) {
        const name = std.mem.sliceTo(&entry.name, 0);
        if (entry.attributes & 0x10 != 0 and entry.attributes & 0x400 == 0 and name.len != 0 and name[0] != '.') {
            var folder: [260]u16 = undefined;
            if (child(&folder, pattern[0..prefix], name)) discover(&folder, @ptrCast(&path));
        }
        if (FindNextFileW(search, &entry) == 0) break;
    }
    conflicts();
    for (candidates[0..candidate_count]) |*c| _ = activate(c, @ptrCast(&path));
    if (preview) return 1;
    if (!multiplayer_active and events.wantsTick()) game.installSoloTick(events.tick);
    for (candidates[0..candidate_count]) |*c| loadMenu(c, @ptrCast(&path));
    game.mod_menu.installBack();
    if (!multiplayer_active) game.mod_menu.installSolo();
    events.ready();
    return 1;
}
const On12Args = extern struct {
    enable: i32 = 1,
    device: usize = 0,
    queues: [2]usize = .{ 0, 0 },
    count: u32 = 0,
    node: u32 = 0,
};
fn createOn12(version: u32) usize {
    var config: [260]u16 = undefined;
    if (!game.supported() or !adjacent(&config, "lego-core.ini") or
        (attach_graphics == null and GetPrivateProfileIntW(wide("Graphics"), wide("D3D9On12"), 0, @ptrCast(&config)) != 1)) return 0;
    const create = resolve(*const fn (u32, *const On12Args, u32) callconv(.winapi) usize, "Direct3DCreate9On12") orelse return 0;
    return create(version, &.{}, 1);
}
pub export fn Direct3DCreate9(version: u32) callconv(.winapi) usize {
    const function = resolve(*const fn (u32) callconv(.winapi) usize, "Direct3DCreate9");
    _ = InitOnceExecuteOnce(&prepared, prepare, 0, 0);
    const translated = createOn12(version);
    const api = if (translated != 0) translated else if (function) |f| f(version) else 0;
    var config: [260]u16 = undefined;
    if (multiplayer_active and adjacent(&config, "clonewars-display.ini")) game.backgroundDevice(api, @ptrCast(&config));
    if (translated != 0) if (attach_graphics) |attach| {
        _ = attach(api, @ptrCast(&graphics_worker));
    };
    events.watch(api);
    return api;
}
pub export fn Direct3DCreate9Ex(version: u32, device: *usize) callconv(.winapi) i32 {
    const f = resolve(*const fn (u32, *usize) callconv(.winapi) i32, "Direct3DCreate9Ex") orelse return @bitCast(@as(u32, 0x80004001));
    return f(version, device);
}
pub export fn D3DPERF_BeginEvent(color: u32, name: [*:0]const u16) callconv(.winapi) i32 {
    const f = resolve(*const fn (u32, [*:0]const u16) callconv(.winapi) i32, "D3DPERF_BeginEvent") orelse return -1;
    return f(color, name);
}
pub export fn D3DPERF_EndEvent() callconv(.winapi) i32 {
    const f = resolve(*const fn () callconv(.winapi) i32, "D3DPERF_EndEvent") orelse return -1;
    return f();
}
fn marker(name: [*:0]const u8, color: u32, value: [*:0]const u16) void {
    const f = resolve(*const fn (u32, [*:0]const u16) callconv(.winapi) void, name) orelse return;
    f(color, value);
}
pub export fn D3DPERF_SetMarker(color: u32, name: [*:0]const u16) callconv(.winapi) void {
    marker("D3DPERF_SetMarker", color, name);
}
pub export fn D3DPERF_SetRegion(color: u32, name: [*:0]const u16) callconv(.winapi) void {
    marker("D3DPERF_SetRegion", color, name);
}
pub export fn D3DPERF_SetOptions(options: u32) callconv(.winapi) void {
    const f = resolve(*const fn (u32) callconv(.winapi) void, "D3DPERF_SetOptions") orelse return;
    f(options);
}
pub export fn D3DPERF_GetStatus() callconv(.winapi) u32 {
    const f = resolve(*const fn () callconv(.winapi) u32, "D3DPERF_GetStatus") orelse return 0;
    return f();
}
pub export fn D3DPERF_QueryRepeatFrame() callconv(.winapi) i32 {
    const f = resolve(*const fn () callconv(.winapi) i32, "D3DPERF_QueryRepeatFrame") orelse return 0;
    return f();
}
pub export fn DebugSetMute() callconv(.winapi) void {
    const f = resolve(*const fn () callconv(.winapi) void, "DebugSetMute") orelse return;
    f();
}
pub export fn DllMain(module: usize, reason: u32, _: usize) callconv(.winapi) i32 {
    if (reason == 1) {
        proxy_module = module;
        _ = DisableThreadLibraryCalls(module);
    }
    return 1;
}

pub export fn lego_core_simulation_tick_v1() callconv(.c) void {
    events.tick();
}

pub export fn lego_core_preview_v1() callconv(.c) void {
    if (game.supported()) return;
    preview = true;
    candidate_count = 0;
    report[0] = 0;
    var unused: usize = 0;
    _ = prepare(&unused, 0, 0);
    preview = false;
}
pub export fn lego_core_before_input_v1(slot: u32, data: *anyopaque) callconv(.c) void {
    events.beforeInput(slot, data);
}
