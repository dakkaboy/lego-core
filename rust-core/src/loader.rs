use crate::{descriptor, events};
use std::ffi::{CStr, OsStr, OsString};
use std::fs::{self, DirEntry};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

const MAX_PATH: usize = 260;
const MAX_MODS: usize = 256;
const REPARSE_POINT: u32 = 0x400;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetPrivateProfileStringW(
        section: *const u16,
        key: *const u16,
        default: *const u16,
        value: *mut u16,
        capacity: u32,
        file: *const u16,
    ) -> u32;
    fn GetPrivateProfileIntW(
        section: *const u16,
        key: *const u16,
        default: i32,
        file: *const u16,
    ) -> u32;
    fn LoadLibraryW(path: *const u16) -> usize;
    fn GetProcAddress(module: usize, name: *const core::ffi::c_char) -> usize;
    fn FreeLibrary(module: usize) -> i32;
    fn GetTempFileNameW(dir: *const u16, prefix: *const u16, unique: u32, path: *mut u16) -> u32;
    fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
}

pub(super) fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

struct Profile(Vec<u16>);

impl Profile {
    fn new(path: &Path) -> Self {
        Self(wide(path))
    }

    fn text<const CAPACITY: usize>(
        &self,
        section: &str,
        key: &str,
        default: &str,
    ) -> Option<String> {
        let mut output = [0; CAPACITY];
        let count = unsafe {
            GetPrivateProfileStringW(
                wide(section).as_ptr(),
                wide(key).as_ptr(),
                wide(default).as_ptr(),
                output.as_mut_ptr(),
                CAPACITY as u32,
                self.0.as_ptr(),
            )
        } as usize;
        if count >= CAPACITY - 1 {
            return None;
        }
        String::from_utf16(&output[..count]).ok()
    }

    fn int(&self, section: &str, key: &str, default: i32) -> i32 {
        unsafe {
            GetPrivateProfileIntW(
                wide(section).as_ptr(),
                wide(key).as_ptr(),
                default,
                self.0.as_ptr(),
            ) as i32
        }
    }
}

fn dll_name(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
}

fn dll_child(dir: &Path, name: &str) -> Option<PathBuf> {
    if name.contains(['\\', '/', ':']) || !dll_name(OsStr::new(name)) {
        return None;
    }
    Some(dir.join(name))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Native,
    Multiplayer,
    Graphics,
    Unknown,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Visiting,
    Loaded,
    Failed,
}

struct Candidate {
    section: String,
    id: String,
    version: String,
    api: String,
    kind: Kind,
    library: Option<PathBuf>,
    menu: Option<PathBuf>,
    priority: i32,
    requires: String,
    conflicts: String,
    hooks: String,
    enabled: bool,
    active: bool,
    legacy: bool,
    graphics_events: bool,
    graphics_transport: bool,
    status: Option<&'static str>,
    detail: String,
    state: State,
}

impl Candidate {
    fn new(section: String) -> Self {
        Self {
            section,
            id: String::new(),
            version: String::new(),
            api: String::new(),
            kind: Kind::Unknown,
            library: None,
            menu: None,
            priority: 0,
            requires: String::new(),
            conflicts: String::new(),
            hooks: String::new(),
            enabled: false,
            active: false,
            legacy: false,
            graphics_events: false,
            graphics_transport: false,
            status: None,
            detail: String::new(),
            state: State::Pending,
        }
    }

    fn reject(&mut self, status: &'static str, detail: &str) {
        if self.status.is_none() {
            self.status = Some(status);
            self.detail = detail.to_owned();
        }
    }

    fn configure(&mut self, config: &Profile) {
        let eligible = match self.kind {
            Kind::Multiplayer => config.int("Mods", "Multiplayer", 1) != 0,
            Kind::Graphics => {
                let dlaa = config
                    .text::<32>("Graphics", "Mode", "Off")
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("DLAA"));
                self.graphics_transport = dlaa
                    || (self.graphics_events
                        && (config.int("Graphics", "ColorGrade", 0) > 0
                            || [
                                "RayTracedContactShadows",
                                "RayTracedBounce",
                                "RayTracedReflections",
                                "RayTracedSpotlights",
                                "Borderless",
                            ]
                            .iter()
                            .any(|key| config.int("Graphics", key, 0) != 0)));
                dlaa || self.graphics_events
            }
            _ => true,
        };
        self.active = self.enabled && eligible;
    }

    fn preflight(&mut self) {
        if !self.active {
            return;
        }
        let status = match self.library.as_deref() {
            _ if self.api != "1" => "unsupported-api",
            None => "invalid-library",
            Some(library) if !regular(library) => "missing-dll",
            Some(library)
                if self.graphics_transport
                    && !regular(&library.with_file_name("lego-dlaa-gpu.exe")) =>
            {
                "missing-worker"
            }
            _ => return,
        };
        // A DLL the core cannot load must not reserve an ID or a hook.
        self.active = false;
        self.reject(status, "");
    }

    fn from_descriptor(path: PathBuf, section: String, config: &Profile) -> Option<Self> {
        let mut candidate = Self::new(section);
        let desc = match descriptor::read(&path) {
            descriptor::Outcome::Found(desc) => desc,
            descriptor::Outcome::Absent => return None,
            failure => {
                let reason = match failure {
                    descriptor::Outcome::Invalid => "invalid-descriptor",
                    descriptor::Outcome::UnsupportedLayout => "unsupported-descriptor",
                    _ => "descriptor-read-failed",
                };
                candidate.reject(reason, "");
                return Some(candidate);
            }
        };
        candidate.menu = match desc.menu {
            descriptor::Menu::None => None,
            descriptor::Menu::Main => Some(path.clone()),
            descriptor::Menu::Companion(file) => {
                path.parent().and_then(|dir| dll_child(dir, &file))
            }
        };
        candidate.library = Some(path);
        candidate.kind = match desc.kind {
            0 => Kind::Native,
            1 => Kind::Multiplayer,
            2 => Kind::Graphics,
            _ => Kind::Unknown,
        };
        candidate.enabled = config.int("Mods", &desc.id, 1) != 0;
        candidate.id = desc.id;
        candidate.version = desc.version;
        candidate.api = desc.api.to_string();
        candidate.requires = desc.requires;
        candidate.conflicts = desc.conflicts;
        candidate.hooks = desc.hooks;
        candidate.priority = desc.priority;
        candidate.graphics_events = desc.graphics_events;
        candidate.configure(config);
        Some(candidate)
    }

    fn from_legacy(dir: &Path, section: String, config: &Profile) -> Option<Self> {
        let manifest = dir.join("mod.ini");
        if !regular(&manifest) {
            return None;
        }
        let profile = Profile::new(&manifest);
        let mut candidate = Self::new(section);
        let (Some(id), Some(version), Some(api), Some(requires), Some(conflicts), Some(hooks)) = (
            profile.text::<128>("Mod", "Id", &candidate.section),
            profile.text::<64>("Mod", "Version", "?"),
            profile.text::<32>("Mod", "Api", "1"),
            profile.text::<512>("Mod", "Requires", ""),
            profile.text::<512>("Mod", "Conflicts", ""),
            profile.text::<512>("Mod", "ExclusiveHooks", ""),
        ) else {
            candidate.reject("invalid-manifest", "");
            return Some(candidate);
        };
        candidate.id = id;
        candidate.version = version;
        candidate.api = api;
        candidate.requires = requires;
        candidate.conflicts = conflicts;
        candidate.hooks = hooks;
        candidate.library = profile
            .text::<260>("Mod", "Library", "")
            .and_then(|name| dll_child(dir, &name));
        candidate.menu = profile
            .text::<260>("Mod", "MenuLibrary", "")
            .and_then(|name| dll_child(dir, &name));
        candidate.kind = match profile.text::<32>("Mod", "Type", "Native").as_deref() {
            Some("Native") => Kind::Native,
            Some("Multiplayer") => Kind::Multiplayer,
            Some("Graphics") => Kind::Graphics,
            _ => Kind::Unknown,
        };
        candidate.enabled = profile.int("Mod", "Enabled", 1) != 0;
        candidate.priority = profile.int("Mod", "Priority", 0);
        candidate.legacy = true;
        candidate.graphics_events = profile.int("Mod", "Events", 0) != 0;
        candidate.configure(config);
        Some(candidate)
    }
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_file() && m.file_attributes() & REPARSE_POINT == 0)
}

fn list(path: &Path) -> Vec<DirEntry> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(DirEntry::file_name);
    entries
}

fn discover(root: &Path, config: &Profile) -> (Vec<Candidate>, Vec<String>) {
    let mut candidates = Vec::new();
    let mut overflow = Vec::new();
    for entry in list(&root.join("mods")) {
        let section = entry.file_name().to_string_lossy().into_owned();
        if section.starts_with('.') || section.contains(['[', ']', '\r', '\n']) {
            continue;
        }
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            continue;
        }
        let candidate = if metadata.is_dir() {
            let mut found = list(&path).into_iter().filter_map(|dll| {
                let file = dll.path();
                if dll_name(&dll.file_name()) && regular(&file) {
                    Candidate::from_descriptor(file, section.clone(), config)
                } else {
                    None
                }
            });
            match (found.next(), found.next()) {
                (Some(_), Some(_)) => {
                    let mut candidate = Candidate::new(section);
                    candidate.reject("multiple-descriptors", "");
                    Some(candidate)
                }
                (Some(candidate), None) => Some(candidate),
                (None, _) => Candidate::from_legacy(&path, section, config),
            }
        } else if metadata.is_file() && dll_name(&entry.file_name()) {
            Candidate::from_descriptor(path, section, config)
        } else {
            None
        };
        if let Some(candidate) = candidate {
            if candidates.len() == MAX_MODS {
                overflow.push(candidate.section);
            } else {
                candidates.push(candidate);
            }
        }
    }
    (candidates, overflow)
}

fn tokens(value: &str) -> impl Iterator<Item = &str> {
    value
        .split([',', ' ', '\t'])
        .filter(|token| !token.is_empty())
}

fn check_conflicts(candidates: &mut [Candidate]) {
    for index in 0..candidates.len() {
        let (previous, next) = candidates.split_at_mut(index + 1);
        let first = &mut previous[index];
        if !first.active {
            continue;
        }
        for other in next.iter_mut().filter(|c| c.active) {
            let reason = if first.id == other.id {
                Some("duplicate-id")
            } else if tokens(&first.conflicts).any(|id| id == other.id)
                || tokens(&other.conflicts).any(|id| id == first.id)
            {
                Some("conflict")
            } else {
                None
            };
            if let Some(reason) = reason {
                first.reject(reason, &other.id);
                other.reject(reason, &first.id);
            } else {
                let hook = tokens(&first.hooks)
                    .find(|hook| tokens(&other.hooks).any(|x| x == *hook))
                    .map(str::to_owned);
                if let Some(hook) = hook {
                    first.reject("exclusive-hook", &hook);
                    other.reject("exclusive-hook", &hook);
                }
            }
        }
    }
}

pub(super) struct Bridge {
    pub prepare_multiplayer: fn(),
    pub menu: fn(usize, &[u16]) -> bool,
}

pub(super) struct GraphicsTransport {
    pub attach: usize,
    pub worker: PathBuf,
}

#[derive(Default)]
pub(super) struct Loaded {
    pub multiplayer: bool,
    pub graphics: Option<GraphicsTransport>,
}

struct Loader<'a> {
    bridge: &'a Bridge,
    preview: bool,
    loaded: Loaded,
    graphics_provider: bool,
}

impl Loader<'_> {
    fn attempt(&mut self, c: &Candidate) -> &'static str {
        let Some(library) = &c.library else {
            return "invalid-library";
        };
        match c.kind {
            Kind::Multiplayer if self.loaded.multiplayer => "duplicate-provider",
            Kind::Multiplayer if self.preview => {
                self.loaded.multiplayer = true;
                "ready"
            }
            Kind::Multiplayer => {
                (self.bridge.prepare_multiplayer)();
                self.loaded.multiplayer = open(library) != 0;
                if self.loaded.multiplayer {
                    "loaded"
                } else {
                    "load-failed"
                }
            }
            Kind::Graphics if c.graphics_transport && self.graphics_provider => {
                "duplicate-provider"
            }
            Kind::Graphics => {
                let worker = library.with_file_name("lego-dlaa-gpu.exe");
                if self.preview {
                    self.graphics_provider |= c.graphics_transport;
                    return "ready";
                }
                let module = open(library);
                if module == 0 {
                    return "load-failed";
                }
                let attach = export(module, c"lego_graphics_attach");
                if c.graphics_transport && attach == 0 {
                    close(module);
                    return "missing-entry";
                }
                if c.graphics_events {
                    let status = register_events(module, c);
                    if status != "loaded" {
                        close(module);
                        return status;
                    }
                }
                if c.graphics_transport {
                    self.loaded.graphics = Some(GraphicsTransport { attach, worker });
                    self.graphics_provider = true;
                }
                "loaded"
            }
            Kind::Native if self.preview => "ready",
            Kind::Native => {
                let module = open(library);
                if module == 0 {
                    return "load-failed";
                }
                let status = register_events(module, c);
                if !matches!(status, "loaded" | "loaded-legacy") {
                    close(module);
                }
                status
            }
            Kind::Unknown => "unknown-type",
        }
    }

    fn activate(&mut self, candidates: &mut [Candidate], at: usize) -> bool {
        match candidates[at].state {
            State::Loaded => return true,
            State::Failed => return false,
            State::Visiting => {
                let id = candidates[at].id.clone();
                candidates[at].reject("dependency-cycle", &id);
                return false;
            }
            State::Pending => {}
        }
        candidates[at].state = State::Visiting;
        if !candidates[at].active {
            candidates[at].reject("disabled", "");
        }
        if candidates[at].status.is_none() {
            let requires = candidates[at].requires.clone();
            for dependency in tokens(&requires) {
                let (id, version) = dependency
                    .split_once('@')
                    .map_or((dependency, None), |(id, v)| (id, Some(v)));
                let status = match candidates.iter().position(|c| c.active && c.id == id) {
                    None => Some("missing-dependency"),
                    Some(other) if version.is_some_and(|v| candidates[other].version != v) => {
                        Some("dependency-version")
                    }
                    Some(other) => {
                        (!self.activate(candidates, other)).then_some("dependency-unavailable")
                    }
                };
                if let Some(status) = status {
                    candidates[at].reject(status, dependency);
                    break;
                }
            }
        }
        let c = &mut candidates[at];
        let status = c.status.unwrap_or_else(|| self.attempt(c));
        c.status = Some(status);
        let ok = matches!(status, "loaded" | "loaded-legacy" | "ready");
        c.state = if ok { State::Loaded } else { State::Failed };
        ok
    }

    fn load_menu(&self, c: &Candidate, config: &Profile) {
        let Some(path) = &c.menu else {
            return;
        };
        if c.state != State::Loaded
            && (c.status != Some("disabled")
                || !c.enabled
                || c.kind != Kind::Graphics
                || c.api != "1"
                || !c.requires.is_empty()
                || !c.conflicts.is_empty()
                || !c.hooks.is_empty())
        {
            return;
        }
        if !regular(path) {
            return;
        }
        let module = open(path);
        if module == 0 {
            return;
        }
        let attach = export(module, c"lego_menu_init_v1");
        if attach == 0 || !(self.bridge.menu)(attach, &config.0) {
            close(module);
        }
    }
}

fn register_events(module: usize, c: &Candidate) -> &'static str {
    let init = export(module, c"lego_mod_init_v1");
    let event = export(module, c"lego_mod_event_v1");
    if init == 0 && event == 0 && c.legacy && c.kind == Kind::Native {
        return "loaded-legacy";
    }
    if init == 0 || event == 0 {
        return "missing-entry";
    }
    let folder: Vec<u16> = c.section.encode_utf16().collect();
    let ok = unsafe {
        let init = std::mem::transmute::<usize, events::Init>(init);
        let event = std::mem::transmute::<usize, events::Callback>(event);
        events::lego_core_events_register(
            Some(init),
            Some(event),
            c.priority,
            folder.as_ptr(),
            folder.len(),
        )
    };
    if ok != 0 { "loaded" } else { "init-failed" }
}

fn open(path: &Path) -> usize {
    unsafe { LoadLibraryW(wide(path).as_ptr()) }
}

fn export(module: usize, name: &CStr) -> usize {
    unsafe { GetProcAddress(module, name.as_ptr()) }
}

fn close(module: usize) {
    unsafe { FreeLibrary(module) };
}

fn report(root: &Path, name: &str, candidates: &[Candidate], overflow: &[String]) {
    use std::fmt::Write;
    let mut ini = String::new();
    for c in candidates {
        let _ = write!(
            ini,
            "[{}]\r\nId={}\r\nVersion={}\r\nApi={}\r\nStatus={}\r\nDetail={}\r\n",
            c.section,
            c.id,
            c.version,
            c.api,
            c.status.unwrap_or("load-failed"),
            c.detail
        );
    }
    for section in overflow {
        let _ = write!(ini, "[{section}]\r\nStatus=capacity\r\n");
    }
    let mut temp = [0; MAX_PATH];
    let path = wide(root);
    let ok = unsafe { GetTempFileNameW(path.as_ptr(), wide("lcs").as_ptr(), 0, temp.as_mut_ptr()) };
    if ok == 0 {
        return;
    }
    let path = PathBuf::from(OsString::from_wide(
        &temp[..temp.iter().position(|&v| v == 0).unwrap_or(MAX_PATH)],
    ));
    let bytes: Vec<u8> = std::iter::once(0xfeff)
        .chain(ini.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    if fs::write(&path, bytes).is_err()
        || unsafe { MoveFileExW(temp.as_ptr(), wide(root.join(name)).as_ptr(), 1) } == 0
    {
        let _ = fs::remove_file(path);
    }
}

pub(super) fn force_on12(root: &Path) -> bool {
    Profile::new(&root.join("lego-core.ini")).int("Graphics", "D3D9On12", 0) == 1
}

pub(super) fn load_mods(root: &Path, preview: bool, bridge: &Bridge) -> Loaded {
    let config = Profile::new(&root.join("lego-core.ini"));
    let (mut candidates, overflow) = discover(root, &config);
    for candidate in &mut candidates {
        candidate.preflight();
    }
    check_conflicts(&mut candidates);
    let mut loader = Loader {
        bridge,
        preview,
        loaded: Loaded::default(),
        graphics_provider: false,
    };
    for at in 0..candidates.len() {
        loader.activate(&mut candidates, at);
    }
    if !loader.preview {
        crate::assets::set_directory(
            root,
            candidates
                .iter()
                .filter(|c| c.state == State::Loaded)
                .map(|c| c.id.clone()),
        );
        for candidate in &candidates {
            loader.load_menu(candidate, &config);
        }
    }
    let name = if loader.preview {
        "lego-core-preview.ini"
    } else {
        "lego-core-status.ini"
    };
    report(root, name, &candidates, &overflow);
    loader.loaded
}

#[cfg(feature = "compat-api")]
pub(crate) fn test_preflight() -> bool {
    let path = std::env::current_exe().unwrap();
    let candidate = |section: &str, id: &str, api: &str, file: PathBuf| {
        let mut candidate = Candidate::new(section.into());
        candidate.id = id.into();
        candidate.api = api.into();
        candidate.version = "1.0".into();
        candidate.kind = Kind::Native;
        candidate.library = Some(file);
        candidate.active = true;
        candidate.enabled = true;
        candidate
    };
    let mut candidates = [
        candidate("a-future", "provider", "2", path.clone()),
        candidate("b-missing", "provider", "1", path.join("missing.dll")),
        candidate("c-provider", "provider", "1", path.clone()),
        candidate("d-dependent", "dependent", "1", path),
    ];
    candidates[0].requires = "unavailable".into();
    candidates[3].requires = "provider@1.0".into();
    for candidate in &mut candidates {
        candidate.preflight();
    }
    check_conflicts(&mut candidates);
    let mut loader = Loader {
        bridge: &Bridge {
            prepare_multiplayer: || unreachable!(),
            menu: |_, _| unreachable!(),
        },
        preview: true,
        loaded: Loaded::default(),
        graphics_provider: false,
    };
    for at in 0..candidates.len() {
        loader.activate(&mut candidates, at);
    }
    candidates.map(|candidate| candidate.status)
        == [
            Some("unsupported-api"),
            Some("missing-dll"),
            Some("ready"),
            Some("ready"),
        ]
}
