const std = @import("std");
const events = @import("events");
extern "kernel32" fn LoadLibraryA([*:0]const u8) callconv(.winapi) usize;
extern "kernel32" fn GetProcAddress(usize, [*:0]const u8) callconv(.winapi) usize;
pub fn main(init: std.process.Init) !void {
    const args = try init.minimal.args.toSlice(init.arena.allocator());
    if (args.len != 2) return error.ExpectedBaselineDll;
    const module = LoadLibraryA(args[1]);
    if (module == 0) return error.LoadFailed;
    if (!events.register(GetProcAddress(module, "lego_mod_init_v1"), GetProcAddress(module, "lego_mod_event_v1"), 0, &.{})) return error.RegistrationFailed;
    events.ready();
    events.tick();
    const address = GetProcAddress(module, "compat_result");
    if (address == 0) return error.MissingResult;
    const get: *const fn () callconv(.c) u32 = @ptrFromInt(address);
    if (get() != 3) return error.Incompatible;
}
