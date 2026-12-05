use std::cell::Cell;
use std::ffi::{c_char, c_void};
use std::sync::Mutex;

const MESSAGE: u32 = 128;
const MAX_LISTENERS: usize = 128;
const MAX_DEPTH: u32 = 8;

#[repr(C)]
pub(crate) struct Message {
    pub(crate) topic: *const c_char,
    pub(crate) bytes: *mut c_void,
    pub(crate) size: u32,
}

#[repr(C)]
pub(crate) struct Api {
    version: u32,
    size: u32,
    send: unsafe extern "C" fn(*const c_char, *mut c_void, u32) -> i32,
    resolve_asset: unsafe extern "C" fn(*const c_char, *const c_char, *mut u16, u32) -> i32,
    model: &'static crate::model::Api,
    gameplay: &'static crate::gameplay::Api,
    render: &'static crate::render::Api,
}

const _: () = assert!(std::mem::offset_of!(Api, render) == 24);

pub(crate) type Init = unsafe extern "C" fn(*const Api) -> u32;
pub(crate) type Callback = unsafe extern "C" fn(u32, usize, *const Message) -> i32;

static API: Api = Api {
    version: 1,
    size: std::mem::size_of::<Api>() as u32,
    send,
    resolve_asset: crate::assets::resolve,
    model: &crate::model::API,
    gameplay: &crate::gameplay::API,
    render: &crate::render::API,
};

struct Listener {
    callback: Callback,
    mask: u32,
    priority: i32,
    folder: Box<[u16]>,
}

struct Registry {
    listeners: Vec<Listener>,
    pending: usize,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    listeners: Vec::new(),
    pending: 0,
});

thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
}

#[cfg_attr(feature = "compat-api", unsafe(no_mangle))]
pub(crate) unsafe extern "C" fn lego_core_events_register(
    init: Option<Init>,
    callback: Option<Callback>,
    priority: i32,
    folder: *const u16,
    len: usize,
) -> i32 {
    let (Some(init), Some(callback)) = (init, callback) else {
        return 0;
    };
    let folder = if len == 0 {
        Box::default()
    } else if folder.is_null() || len >= 260 {
        return 0;
    } else {
        Box::from(unsafe { std::slice::from_raw_parts(folder, len) })
    };
    {
        let mut registry = REGISTRY.lock().unwrap();
        if registry.listeners.len() + registry.pending >= MAX_LISTENERS {
            return 0;
        }
        registry.pending += 1;
    }
    let mask = unsafe { init(&API) };
    let mut registry = REGISTRY.lock().unwrap();
    registry.pending -= 1;
    if mask == 0 {
        return 0;
    }
    let at = registry.listeners.partition_point(|listener| {
        listener.priority > priority || (listener.priority == priority && listener.folder <= folder)
    });
    registry.listeners.insert(
        at,
        Listener {
            callback,
            mask,
            priority,
            folder,
        },
    );
    1
}

#[cfg_attr(feature = "compat-api", unsafe(no_mangle))]
pub(super) unsafe extern "C" fn lego_core_events_emit(
    event: u32,
    value: usize,
    payload: *const Message,
) -> i32 {
    DEPTH.with(|depth| {
        let nesting = depth.get();
        if nesting >= MAX_DEPTH {
            return 0;
        }
        depth.set(nesting + 1);
        // Callbacks can synchronously emit another message. Snapshot matching listeners before
        // calling into a mod so no registry lock is held while a foreign callback runs.
        let mut callbacks = [None; MAX_LISTENERS];
        for (slot, listener) in callbacks.iter_mut().zip(
            REGISTRY
                .lock()
                .unwrap()
                .listeners
                .iter()
                .filter(|listener| listener.mask & event != 0),
        ) {
            *slot = Some(listener.callback);
        }
        let consumed = callbacks
            .into_iter()
            .map_while(|callback| callback)
            .any(|callback| {
                let result = unsafe { callback(event, value, payload) };
                (result != 0 && (event == MESSAGE || event == crate::render::NATIVE_SHADER_EVENT))
                    || crate::gameplay::consumes(event, result)
            });
        depth.set(nesting);
        i32::from(consumed)
    })
}

unsafe extern "C" fn send(topic: *const c_char, bytes: *mut c_void, size: u32) -> i32 {
    if topic.is_null() || (size != 0 && bytes.is_null()) || DEPTH.with(Cell::get) == 0 {
        return 0;
    }
    let payload = Message { topic, bytes, size };
    unsafe { lego_core_events_emit(MESSAGE, 0, &payload) }
}

#[cfg_attr(feature = "compat-api", unsafe(no_mangle))]
pub(super) extern "C" fn lego_core_events_wants(event: u32) -> i32 {
    i32::from(
        REGISTRY
            .lock()
            .unwrap()
            .listeners
            .iter()
            .any(|listener| listener.mask & event != 0),
    )
}
