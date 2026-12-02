const std = @import("std");
const game = @import("game_adapter");
const win = game.platform;
const Message = extern struct { topic: [*:0]const u8, bytes: ?*anyopaque, size: u32 };
const Api = extern struct { version: u32 = 1, size: u32 = @sizeOf(Api), send: *const fn (?[*:0]const u8, ?*anyopaque, u32) callconv(.c) i32 = send };
const Callback = *const fn (u32, usize, ?*const Message) callconv(.c) i32;
const Listener = struct { callback: Callback, mask: u32, priority: i32, folder: [260]u16 };
const api: Api = .{};
var listeners: [128]Listener = undefined;
var count: usize = 0;
threadlocal var depth: usize = 0;
pub fn register(init: usize, event: usize, priority: i32, folder: []const u16) bool {
    if (init == 0 or event == 0 or count == listeners.len) return false;
    const start: *const fn (*const Api) callconv(.c) u32 = @ptrFromInt(init);
    const mask = start(&api);
    if (mask == 0) return false;
    var at = count;
    while (at > 0) {
        const prev = &listeners[at - 1];
        if (prev.priority > priority or (prev.priority == priority and std.mem.order(u16, std.mem.sliceTo(&prev.folder, 0), folder) != .gt)) break;
        listeners[at] = prev.*;
        at -= 1;
    }
    listeners[at] = .{ .callback = @ptrFromInt(event), .mask = mask, .priority = priority, .folder = @splat(0) };
    @memcpy(listeners[at].folder[0..folder.len], folder);
    count += 1;
    return true;
}
fn dispatch(kind: u32, value: usize, message: ?*const Message) i32 {
    if (depth >= 8) return 0;
    depth += 1;
    defer depth -= 1;
    for (listeners[0..count]) |*listener| {
        if (listener.mask & kind != 0 and listener.callback(kind, value, message) != 0 and kind == 128) return 1;
    }
    return 0;
}
fn send(topic: ?[*:0]const u8, bytes: ?*anyopaque, size: u32) callconv(.c) i32 {
    if (depth == 0 or topic == null or (size != 0 and bytes == null)) return 0;
    return dispatch(128, 0, &.{ .topic = topic.?, .bytes = bytes, .size = size });
}
pub fn ready() void {
    _ = dispatch(1, 0, null);
}
var last_level: i32 = -1;
var last_clock: ?u32 = null;
pub fn presented(device: usize) void {
    const level = game.observedLevel();
    if (level != last_level) {
        if (last_level >= 0) _ = dispatch(16, @intCast(last_level), null);
        last_level = level;
        last_clock = null;
        if (level >= 0) _ = dispatch(8, @intCast(level), null);
    }
    const clock = game.observedClock();
    if (level >= 0 and last_clock != clock) {
        last_clock = clock;
        _ = dispatch(32, clock, null);
    }
    _ = dispatch(64, device, null);
}
fn slot(object: usize, index: usize, wrapper: usize, previous: *usize) void {
    if (object == 0) return;
    const ptr: *usize = @ptrFromInt(win.load(usize, object) + index * @sizeOf(usize));
    if (ptr.* == wrapper or previous.* != 0) return;
    var old: u32 = 0;
    if (win.VirtualProtect(@intFromPtr(ptr), 4, 4, &old) == 0) return;
    previous.* = ptr.*;
    ptr.* = wrapper;
    _ = win.VirtualProtect(@intFromPtr(ptr), 4, old, &old);
}
var original_create: usize = 0;
var original_reset: usize = 0;
var original_present: usize = 0;
var observed: usize = 0;
fn create(object: usize, adapter: u32, kind: u32, window: usize, flags: u32, params: usize, out: ?*usize) callconv(.winapi) i32 {
    const native: *const @TypeOf(create) = @ptrFromInt(original_create);
    const hr = native(object, adapter, kind, window, flags, params, out);
    if (hr >= 0 and out != null and observed == 0 and out.?.* != 0) {
        observed = out.?.*;
        slot(observed, 16, @intFromPtr(&reset), &original_reset);
        slot(observed, 17, @intFromPtr(&present), &original_present);
        _ = dispatch(2, observed, null);
    }
    return hr;
}
fn reset(device: usize, params: usize) callconv(.winapi) i32 {
    const native: *const @TypeOf(reset) = @ptrFromInt(original_reset);
    const hr = native(device, params);
    if (hr >= 0 and device == observed) _ = dispatch(4, device, null);
    return hr;
}
fn present(device: usize, a: usize, b: usize, c: usize, d: usize) callconv(.winapi) i32 {
    const native: *const @TypeOf(present) = @ptrFromInt(original_present);
    if (device == observed) presented(device);
    return native(device, a, b, c, d);
}
pub fn watch(object: usize) void {
    if (count != 0) slot(object, 16, @intFromPtr(&create), &original_create);
}

pub fn wantsTick() bool {
    for (listeners[0..count]) |*listener| if (listener.mask & 256 != 0) return true;
    return false;
}
pub fn tick() callconv(.c) void {
    _ = dispatch(256, 0, null);
}

pub fn beforeInput(player_slot: u32, data: *anyopaque) void {
    _ = dispatch(512, player_slot, &.{ .topic = "clonewars.player.input", .bytes = data, .size = 12 });
}
