use std::ffi::CStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const INVALID: i32 = -1;
const NOT_FOUND: i32 = 0;
const MAX_NAME: usize = 1024;
static ASSETS: OnceLock<Assets> = OnceLock::new();

struct Assets {
    directory: PathBuf,
    loaded: Vec<String>,
}

pub(super) fn set_directory(game: &Path, loaded: impl Iterator<Item = String>) {
    let Ok(game) = game.canonicalize() else {
        return;
    };
    let Ok(directory) = game.join("mods").join("assets").canonicalize() else {
        return;
    };
    if directory.starts_with(&game) && directory.is_dir() {
        let _ = ASSETS.set(Assets {
            directory,
            loaded: loaded.collect(),
        });
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() < 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn relative_name(name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.len() > MAX_NAME {
        return None;
    }
    let mut relative = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        {
            return None;
        }
        relative.push(part);
    }
    Some(relative)
}

impl Assets {
    fn find(&self, id: &str, relative: &Path) -> Option<PathBuf> {
        let mut matches = self
            .loaded
            .iter()
            .filter(|loaded| loaded.eq_ignore_ascii_case(id));
        let registered_id = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let mod_path = self.directory.join(registered_id);
        let root = mod_path.canonicalize().ok()?;
        if root.parent() != Some(self.directory.as_path())
            || !root
                .file_name()?
                .to_str()?
                .eq_ignore_ascii_case(registered_id)
            || !root.is_dir()
        {
            return None;
        }
        let path = root.join(relative).canonicalize().ok()?;
        (path.starts_with(&root) && path.is_file()).then_some(path)
    }
}

pub(super) unsafe extern "C" fn resolve(
    mod_id: *const std::ffi::c_char,
    name: *const std::ffi::c_char,
    output: *mut u16,
    capacity: u32,
) -> i32 {
    if mod_id.is_null() || name.is_null() || (output.is_null() && capacity != 0) {
        return INVALID;
    }
    let Ok(id) = (unsafe { CStr::from_ptr(mod_id) }).to_str() else {
        return INVALID;
    };
    let Ok(name) = (unsafe { CStr::from_ptr(name) }).to_str() else {
        return INVALID;
    };
    if !valid_id(id) {
        return INVALID;
    }
    let Some(relative) = relative_name(name) else {
        return INVALID;
    };
    let Some(path) = ASSETS.get().and_then(|assets| assets.find(id, &relative)) else {
        return NOT_FOUND;
    };
    let required = path.as_os_str().encode_wide().count() + 1;
    if capacity as usize >= required {
        let wide = path.as_os_str().encode_wide().chain([0]);
        for (index, word) in wide.enumerate() {
            unsafe { output.add(index).write(word) };
        }
    }
    required as i32
}

#[cfg(feature = "compat-api")]
pub(super) fn test_resolution() -> bool {
    let exe = std::env::current_exe().unwrap();
    let fixture = exe.parent().unwrap().join("asset-fixture");
    let directory = fixture.join("mods").join("assets");
    let models = directory.join("demo").join("models");
    let disabled = directory.join("disabled");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(&disabled).unwrap();
    std::fs::write(models.join("custom.glb"), b"fixture").unwrap();
    std::fs::write(disabled.join("custom.glb"), b"fixture").unwrap();
    set_directory(&fixture, ["demo".to_owned()].into_iter());

    let read = |id: &CStr, name: &CStr, output: &mut [u16]| unsafe {
        resolve(
            id.as_ptr(),
            name.as_ptr(),
            output.as_mut_ptr(),
            output.len() as u32,
        )
    };
    let size = read(c"DEMO", c"models/custom.glb", &mut []);
    let mut buffer = vec![0xffff; size.max(0) as usize];
    let mut short = [7u16];
    let expected = models.join("custom.glb").canonicalize().unwrap();
    let verified = size > 1
        && read(c"demo", c"models\\custom.glb", &mut short) == size
        && short == [7]
        && read(c"demo", c"models/custom.glb", &mut buffer) == size
        && buffer
            .into_iter()
            .eq(expected.as_os_str().encode_wide().chain([0]))
        && read(c"demo", c"../disabled/custom.glb", &mut []) == INVALID
        && read(c"demo", c"C:/custom.glb", &mut []) == INVALID
        && read(c"disabled", c"custom.glb", &mut []) == NOT_FOUND
        && read(c"demo", c"missing.glb", &mut []) == NOT_FOUND;
    std::fs::remove_file(models.join("custom.glb")).unwrap();
    std::fs::remove_file(disabled.join("custom.glb")).unwrap();
    verified
}
