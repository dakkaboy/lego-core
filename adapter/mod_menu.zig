const std = @import("std");
const win = @import("win32.zig");
const hooks = @import("hook_transaction.zig");
const Callback = *const fn (u32, u32, u32) callconv(.c) ?[*:0]const u8;
// provider(row, activate, language): row 0 is the page title, rows 1..5 are controls.
// Callback labels are copied by the native string setter before the next call.
var pages: [32]Callback = undefined;
var count: usize = 0;
const ProviderInit = *const fn ([*:0]const u16, *const @TypeOf(register)) callconv(.c) i32;
var registering = false;
pub fn loadProvider(address: usize, config: [*:0]const u16) bool {
    const previous = count;
    const init: ProviderInit = @ptrFromInt(address);
    registering = true;
    defer registering = false;
    if (init(config, register) != 0 and count > previous) return true;
    count = previous;
    return false;
}
fn register(callback: Callback) callconv(.c) i32 {
    if (!registering or count == pages.len) return 0;
    for (pages[0..count]) |p| if (p == callback) return 0;
    pages[count] = callback;
    count += 1;
    return 1;
}
const load = win.load;
const store = win.store;
const String = *const fn (usize, [*:0]const u8) callconv(.{ .x86_thiscall = .{} }) usize;
const caption: String = @ptrFromInt(0x7679a0);
const translate: *const fn ([*:0]const u8, ?*usize) callconv(.c) [*:0]const u8 = @ptrFromInt(0x584560);
const row_offsets = [_]usize{ 0x44, 0x3c, 0x4c, 0x50, 0x54, 0x48, 0x40, 0x58 };
const Slot = struct { widget: usize, flag: u32, text: [256:0]u8 };
var rows: [8]Slot = undefined;
var original_spacing: f32 = 0;
var root_spacing: f32 = 0;
var order: [8]usize = undefined;
fn refresh(focus: usize) void {
    const group = load(usize, 0xfb0b4c);
    const rebuild: *const fn (usize, u32, usize) callconv(.{ .x86_thiscall = .{} }) void = @ptrFromInt(0x6bd8a0);
    const select: *const fn (usize, u32, i32, u32) callconv(.{ .x86_thiscall = .{} }) void = @ptrFromInt(0x6b1810);
    var index: i32 = 0;
    for (order) |slot| {
        if (rows[slot].widget == focus) break;
        if (load(u32, rows[slot].widget + 0x58) != 0) index += 1;
    }
    store(f32, group + 0x114, if (current != null or directory) original_spacing else root_spacing);
    rebuild(group, 5, 0);
    select(group, 0, index, 0);
    const highlight: *const fn (usize, u32, i32, u32, u32) callconv(.{ .x86_thiscall = .{} }) void = @ptrFromInt(0x6bbac0);
    highlight(group, 1, load(i32, group + 0x1d0), 0, 0);
}
var menu: usize = 0;
var lang: u32 = 0;
var current: ?usize = null;
var directory = false;
var batch: usize = 0;
fn localized(en: [*:0]const u8, ru: [*:0]const u8, ansi: [*:0]const u8) [*:0]const u8 {
    return switch (lang) {
        1 => ru,
        2 => ansi,
        else => en,
    };
}
fn set(i: usize, label: ?[*:0]const u8) void {
    const w = rows[i].widget;
    store(u32, w + 0x58, if (label != null) rows[1].flag else 0);
    if (label) |txt| _ = caption(w + 0x74, txt);
}
fn root() void {
    for (&rows) |*r| {
        _ = caption(r.widget + 0x74, &r.text);
        store(u32, r.widget + 0x58, r.flag);
    }
    current = null;
    directory = false;
    batch = 0;
    set(0, if (count == 1) pages[0](0, 0, lang) else localized("Mods", "Моды", "\xcc\xee\xe4\xfb"));
}
fn draw() void {
    if (current) |page| {
        for (0..5) |i| set(order[i], pages[page](@intCast(i + 1), 0, lang));
        set(order[5], null);
        set(order[6], null);
    } else {
        for (0..5) |i| set(order[i], if (batch + i < count) pages[batch + i](0, 0, lang) else null);
        set(order[5], if (batch + 5 < count) localized("Next", "Далее", "\xc4\xe0\xeb\xe5\xe5") else null);
        set(order[6], if (batch != 0) localized("Previous", "Назад", "\xcd\xe0\xe7\xe0\xe4") else null);
    }
    set(order[7], localized("Back", "Назад", "\xcd\xe0\xe7\xe0\xe4"));
}
pub fn initialized(self: usize) callconv(.c) void {
    menu = 0;
    current = null;
    directory = false;
    if (count == 0 or !win.accessible(self, 0x60, false)) return;
    const key = std.mem.span(translate("NEW_GAME", null));
    lang = if (std.mem.startsWith(u8, key, "Но")) 1 else if (std.mem.startsWith(u8, key, "\xcd\xee")) 2 else 0;
    for (row_offsets, 0..) |offset, i| {
        const w = load(usize, self + offset);
        if (!win.accessible(w, 0x7c, true)) return;
        const buffer = load(usize, w + 0x78);
        rows[i] = .{ .widget = w, .flag = load(u32, w + 0x58), .text = @splat(0) };
        if (buffer != 0) {
            if (!win.accessible(buffer, 2, false)) return;
            const len = load(u16, buffer) & 0x7fff;
            if (len >= 256 or !win.accessible(buffer + 2, len, false)) return;
            @memcpy(rows[i].text[0..len], @as([*]const u8, @ptrFromInt(buffer + 2))[0..len]);
        }
    }
    if (rows[0].flag != 0 or rows[1].flag == 0) return;
    const group = load(usize, 0xfb0b4c);
    if (!win.accessible(group, 0x1e0, true)) return;
    var row = load(usize, group + 0x7c);
    for (&order) |*slot| {
        for (&rows, 0..) |*r, i| {
            if (r.widget == row) {
                slot.* = i;
                break;
            }
        } else return;
        row = load(usize, row + 8);
    }
    if (row != 0) return;
    const spacing = load(f32, group + 0x114);
    original_spacing = spacing;
    root_spacing = if (spacing > 0.02 and spacing <= 0.04) spacing - 0.005 else spacing;
    store(f32, group + 0x114, root_spacing);
    menu = self;
    set(0, if (count == 1) pages[0](0, 0, lang) else localized("Mods", "Моды", "\xcc\xee\xe4\xfb"));
}
pub fn configured(self: usize) callconv(.c) void {
    if (menu == 0 or self != menu) return;
    if (current != null or directory) {
        draw();
        return;
    }
    for (&rows, 0..) |*r, i| if (i != 0) {
        r.flag = load(u32, r.widget + 0x58);
    };
    store(u32, rows[0].widget + 0x58, rows[1].flag);
}
pub fn selected(self: usize, item: usize) callconv(.c) i32 {
    if (self != menu or menu == 0 or item == 0) return 0;
    for (order, 0..) |slot, i| if (rows[slot].widget == item) {
        var focus = item;
        if (current == null and !directory) {
            if (slot != 0) return 0;
            focus = rows[order[0]].widget;
            if (count == 1) current = 0 else directory = true;
        } else if (i == 7) {
            if (current != null and count > 1) {
                current = null;
                directory = true;
            } else {
                root();
                refresh(rows[0].widget);
                return 1;
            }
        } else if (current) |page| {
            if (i < 5) _ = pages[page](@intCast(i + 1), 1, lang);
        } else if (i == 5 and batch + 5 < count) {
            batch += 5;
        } else if (i == 6 and batch >= 5) {
            batch -= 5;
        } else if (i < 5 and batch + i < count) {
            current = batch + i;
        }
        draw();
        refresh(focus);
        return 1;
    };
    return 0;
}
const Init = *const fn (usize, usize) callconv(.{ .x86_thiscall = .{} }) void;
const Config = *const fn (usize) callconv(.{ .x86_thiscall = .{} }) void;
const Select = *const fn (usize, i32) callconv(.{ .x86_thiscall = .{} }) usize;
fn initSolo(self: usize, arg: usize) callconv(.{ .x86_thiscall = .{} }) void {
    @as(Init, @ptrFromInt(0x757f60))(self, arg);
    initialized(self);
}
fn configSolo(self: usize) callconv(.{ .x86_thiscall = .{} }) void {
    @as(Config, @ptrFromInt(0x75e770))(self);
    configured(self);
}
fn selectSolo(group: usize, index: i32) callconv(.{ .x86_thiscall = .{} }) usize {
    const item = @as(Select, @ptrFromInt(0x6b15d0))(group, index);
    return if (selected(menu, item) != 0) 0 else item;
}
pub fn installSolo() void {
    if (count == 0) return;
    const sites = [_]usize{ 0x76010f, 0x7600e7, 0x758272 };
    const originals = [_]usize{ 0x757f60, 0x75e770, 0x6b15d0 };
    const targets = [_]usize{ @intFromPtr(&initSolo), @intFromPtr(&configSolo), @intFromPtr(&selectSolo) };
    var bytes: [3][5]u8 = undefined;
    var patches: [3]hooks.Patch = undefined;
    for (sites, originals, targets, 0..) |at, old, to, i| {
        bytes[i][0] = if (i == 1) 0xe9 else 0xe8;
        std.mem.writeInt(u32, bytes[i][1..5], old -% (at + 5), .little);
        patches[i] = .{ .address = at, .expected = &bytes[i], .target = to, .opcode = bytes[i][0] };
    }
    _ = hooks.apply(&patches);
}

pub fn back() callconv(.c) i32 {
    const frontend = load(usize, 0xfb087c);
    if (menu == 0 or (!directory and current == null) or !win.accessible(frontend, 0x410, false) or load(u32, frontend + 0x408) != 5 or load(i32, frontend + 0x40c) != -1) return 0;
    return selected(menu, rows[order[7]].widget);
}
extern "user32" fn GetForegroundWindow() callconv(.winapi) usize;
extern "user32" fn GetWindowThreadProcessId(usize, *u32) callconv(.winapi) u32;
extern "user32" fn GetAsyncKeyState(i32) callconv(.winapi) i16;
extern "kernel32" fn LoadLibraryExW([*:0]const u16, usize, u32) callconv(.winapi) usize;
extern "kernel32" fn GetProcAddress(usize, [*:0]const u8) callconv(.winapi) usize;
const Pad = extern struct { packet: u32, buttons: u16, rest: [10]u8 };
var get_pad: ?*const fn (u32, *Pad) callconv(.winapi) u32 = null;
var checked = false;
var held: bool = false;
fn menuUpdate(self: usize) callconv(.{ .x86_thiscall = .{} }) void {
    const original: Config = @ptrFromInt(0x758250);
    var pid: u32 = 0;
    if (menu == self and (directory or current != null) and GetWindowThreadProcessId(GetForegroundWindow(), &pid) != 0 and pid == win.GetCurrentProcessId()) {
        if (!checked) {
            checked = true;
            const module = LoadLibraryExW(std.unicode.utf8ToUtf16LeStringLiteral("xinput1_4.dll"), 0, 0x800);
            if (module != 0) {
                const addr = GetProcAddress(module, "XInputGetState");
                if (addr != 0) get_pad = @ptrFromInt(addr);
            }
        }
        var down = (GetAsyncKeyState(27) | GetAsyncKeyState(8)) < 0;
        var pad: Pad = undefined;
        if (get_pad) |get| {
            if (get(0, &pad) == 0) down = down or pad.buttons & 0x2000 != 0;
        }
        const edge = down and !held;
        held = down;
        if (edge and back() != 0) return;
    } else held = false;
    original(self);
}
pub fn installBack() void {
    if (count == 0) return;
    const site: usize = 0x760127;
    var bytes = [_]u8{ 0xe8, 0, 0, 0, 0 };
    std.mem.writeInt(u32, bytes[1..5], @as(u32, 0x758250) -% (site + 5), .little);
    _ = hooks.apply(&.{.{ .address = site, .target = @intFromPtr(&menuUpdate), .opcode = 0xe8, .expected = &bytes }});
}
