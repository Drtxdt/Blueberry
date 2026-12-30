//! Loadable builtin for the enhanced Bash child. Bash exports the documented
//! GNU Readline API. Do not read terminal input or change the user's inputrc.
//! Readline keeps ownership of editing, multibyte input, paste and undo.
use std::{
    cell::RefCell,
    env,
    ffi::{CStr, CString, c_char, c_int, c_void},
    fs::{File, OpenOptions},
    io::{BufRead, BufReader, ErrorKind, Write},
    os::{fd::AsRawFd, unix::fs::OpenOptionsExt},
    time::{Duration, Instant},
};

type Command = unsafe extern "C" fn(c_int, c_int) -> c_int;
type Hook = unsafe extern "C" fn();
type Keymap = *mut c_void;

#[repr(C)]
struct PollFd {
    fd: c_int,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    static mut rl_line_buffer: *const c_char;
    static mut rl_point: c_int;
    static mut rl_end: c_int;
    static mut rl_done: c_int;
    static mut rl_redisplay_function: Option<Hook>;
    static mut rl_deprep_term_function: Option<Hook>;
    fn rl_get_screen_size(rows: *mut c_int, cols: *mut c_int);
    fn rl_get_keymap() -> Keymap;
    fn rl_get_keymap_name(map: Keymap) -> *const c_char;
    fn rl_function_of_keyseq(seq: *const c_char, map: Keymap, kind: *mut c_int) -> *mut c_void;
    fn rl_bind_keyseq_in_map(seq: *const c_char, command: Option<Command>, map: Keymap) -> c_int;
    fn rl_named_function(name: *const c_char) -> Option<Command>;
    fn rl_begin_undo_group() -> c_int;
    fn rl_delete_text(start: c_int, end: c_int) -> c_int;
    fn rl_insert_text(text: *const c_char) -> c_int;
    fn rl_end_undo_group() -> c_int;
    fn poll(fds: *mut PollFd, n: usize, timeout: c_int) -> c_int;
}

#[repr(C)]
pub struct Builtin {
    name: *const c_char,
    function: unsafe extern "C" fn(*mut c_void) -> c_int,
    flags: c_int,
    long_doc: *const *const c_char,
    short_doc: *const c_char,
    handle: *mut c_void,
}
static mut DOC: [*const c_char; 2] = [
    c"Enable Blueberry for this prompt".as_ptr(),
    std::ptr::null(),
];
#[unsafe(no_mangle)]
pub static mut blueberry_line_struct: Builtin = Builtin {
    name: c"blueberry_line".as_ptr(),
    function: arm,
    flags: 1,
    long_doc: (&raw const DOC).cast(),
    short_doc: c"blueberry_line".as_ptr(),
    handle: std::ptr::null_mut(),
};

struct Binding {
    map: Keymap,
    key: &'static CStr,
    old: Option<Command>,
    new: Command,
}

struct Bridge {
    input: File,
    output: BufReader<File>,
    display: Option<Hook>,
    deprep: Option<Hook>,
    bindings: Vec<Binding>,
    active: bool,
    sequence: u64,
    partial: Vec<u8>,
    last: String,
    size: (c_int, c_int),
}

thread_local! {
    // Readline is single-threaded. Do not hold a borrow across callbacks
    // that may reenter Readline, e.g. native history, completion or search.
    static STATE: RefCell<Option<Bridge>> = const {RefCell::new(None)};
}

fn with_state<T>(f: impl FnOnce(&mut Bridge) -> T) -> Option<T> {
    STATE.with(|s| Some(f(s.try_borrow_mut().ok()?.as_mut()?)))
}

fn snapshot() -> Option<String> {
    // SAFETY: invoked only from Readline callbacks. End and point are byte
    // offsets and the valid buffer is NUL terminated. Never retain it.
    unsafe {
        if rl_line_buffer.is_null() || rl_end < 0 || rl_end > 32768 || rl_done != 0 {
            return None;
        }
        let line = CStr::from_ptr(rl_line_buffer).to_str().ok()?;
        if line.len() != rl_end as usize || line.chars().any(char::is_control) {
            return None;
        }
        let point = line.get(..rl_point as usize)?.chars().count();
        let cwd = env::current_dir().ok()?;
        let dir = cwd.to_str()?;
        if dir.chars().any(char::is_control) {
            return None;
        }
        Some(format!("{point}\t{dir}\t{line}"))
    }
}

impl Bridge {
    unsafe fn new() -> Option<Self> {
        let socket = std::path::PathBuf::from(env::var_os("BLUEBERRY_EDITOR_SOCKET")?);
        let dir = socket.parent()?;
        // Linux O_NONBLOCK. Fail back to native bindings if the server exits.
        let input = OpenOptions::new()
            .write(true)
            .custom_flags(0o4000)
            .open(dir.join("overlay.in"))
            .ok()?;
        let output = OpenOptions::new()
            .read(true)
            .custom_flags(0o4000)
            .open(dir.join("overlay.out"))
            .ok()?;
        Some(Bridge {
            input,
            output: BufReader::new(output),
            display: unsafe { rl_redisplay_function },
            deprep: unsafe { rl_deprep_term_function },
            bindings: vec![],
            active: false,
            sequence: 0,
            partial: Vec::new(),
            last: String::new(),
            size: (0, 0),
        })
    }

    fn send(&mut self, msg: &str) -> Option<()> {
        self.input.write_all(format!("{msg}\0").as_bytes()).ok()
    }

    fn ask(&mut self, op: &str) -> Option<String> {
        self.sequence = self.sequence.wrapping_add(1);
        let token = format!("{}\t", self.sequence);
        self.send(&format!("readline\t{token}{op}"))?;
        let deadline = Instant::now() + Duration::from_millis(50);
        let mut ready = PollFd {
            fd: self.output.get_ref().as_raw_fd(),
            events: 1,
            revents: 0,
        };
        loop {
            let remaining = deadline.checked_duration_since(Instant::now())?;
            if self.output.buffer().is_empty() {
                // SAFETY: a single live pollfd. Signals such as SIGCHLD can
                // interrupt poll even when the answer is already in flight.
                let n = unsafe { poll(&mut ready, 1, remaining.as_millis() as c_int + 1) };
                if n < 0 && std::io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                    continue;
                }
                if n <= 0 {
                    self.send("clear");
                    return None;
                }
            }
            match self.output.read_until(0, &mut self.partial) {
                Err(e) if e.kind() == ErrorKind::WouldBlock && self.partial.len() < 131072 => {
                    continue;
                }
                Ok(n) if n > 0 && self.partial.pop() == Some(0) => {}
                _ => return None,
            }
            // Never apply a delayed edit to another key or a later prompt.
            let answer = String::from_utf8(std::mem::take(&mut self.partial)).ok()?;
            if let Some(reply) = answer.strip_prefix(&token) {
                return Some(reply.to_owned());
            }
        }
    }

    unsafe fn bind(&mut self, map: Keymap, key: &'static CStr, name: &'static CStr, new: Command) {
        if self.bindings.iter().any(|k| k.map == map && k.key == key) {
            return;
        }
        let mut kind = -1;
        // SAFETY: map is the current Readline keymap. Functions, macros and
        // prefix maps have different types. Keep custom mappings intact.
        let ptr = unsafe { rl_function_of_keyseq(key.as_ptr(), map, &mut kind) };
        let old = if key == c"\x1b" && kind == 1 {
            // Vi insert uses the prefix map's standalone escape to enter
            // command mode. Preserve that action even when a menu is open.
            let label = unsafe { rl_get_keymap_name(map) };
            if !label.is_null()
                && unsafe { CStr::from_ptr(label) }
                    .to_bytes()
                    .starts_with(b"vi")
            {
                unsafe { rl_named_function(name.as_ptr()) }
            } else {
                None
            }
        } else {
            let Some(expected) = (unsafe { rl_named_function(name.as_ptr()) }) else {
                return;
            };
            if kind != 0 || ptr != expected as *mut c_void {
                return;
            }
            Some(expected)
        };
        if unsafe { rl_bind_keyseq_in_map(key.as_ptr(), Some(new), map) } == 0 {
            self.bindings.push(Binding { map, key, old, new });
        }
    }

    unsafe fn keys(&mut self) {
        let map = unsafe { rl_get_keymap() };
        if map.is_null() || self.bindings.iter().any(|k| k.map == map) {
            return;
        }
        unsafe {
            self.bind(map, c"\t", c"complete", take);
            self.bind(map, c"\x1b[A", c"previous-history", prev);
            self.bind(map, c"\x1bOA", c"previous-history", prev);
            self.bind(map, c"\x1b[B", c"next-history", next);
            self.bind(map, c"\x1bOB", c"next-history", next);
            self.bind(map, c"\x1b", c"vi-movement-mode", cancel);
        }
    }
}

// These wrappers must call the saved functions outside any RefCell borrow.
unsafe extern "C" fn display() {
    if let Some(Some(old)) = with_state(|s| s.display) {
        unsafe { old() };
    }
    with_state(|s| {
        if !s.active {
            return;
        }
        // SAFETY: the name is owned by Readline and used only in this call.
        let name = unsafe { rl_get_keymap_name(rl_get_keymap()) };
        let command_mode = !name.is_null()
            && unsafe { CStr::from_ptr(name) }
                .to_bytes()
                .starts_with(b"vi-command");
        let line = snapshot().filter(|_| !command_mode).unwrap_or_default();
        let mut size = (0, 0);
        unsafe { rl_get_screen_size(&mut size.0, &mut size.1) };
        let same_edit = line == s.last;
        if same_edit && size == s.size {
            return;
        }
        s.size = size;
        s.last = line.clone();
        if line.is_empty() || line.ends_with('\t') {
            s.send("clear");
        } else {
            // Readline redisplays after SIGWINCH. Reflow the current
            // selection without starting over or reopening an accepted
            // menu. The snapshot includes the cursor and working directory.
            let op = if same_edit { "resize" } else { "auto" };
            s.send(&format!(
                "{op}\t{}\t{}\t{}\t{line}",
                std::process::id(),
                size.1,
                size.0
            ));
        }
    });
}

unsafe extern "C" fn deprep() {
    let old = with_state(|s| {
        if s.active {
            s.active = false;
            s.send("clear");
        }
        s.deprep
    });
    if let Some(Some(old)) = old {
        unsafe { old() }
    }
}

unsafe extern "C" fn arm(_: *mut c_void) -> c_int {
    STATE.with(|state| {
        let mut guard = state.borrow_mut();
        if guard.is_none() {
            let Some(bridge) = (unsafe { Bridge::new() }) else {
                return 1;
            };
            *guard = Some(bridge);
            // SAFETY: these hooks have the public rl_voidfunc_t signature.
            // Restore both on unload. They are inert outside a primary prompt.
            unsafe {
                rl_redisplay_function = Some(display);
                rl_deprep_term_function = Some(deprep);
            }
        }
        if let Some(s) = guard.as_mut() {
            unsafe { s.keys() };
            s.active = true;
            s.last.clear();
        }
        0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn blueberry_line_builtin_unload(_: *const c_char) {
    STATE.with(|state| {
        if let Some(mut s) = state.borrow_mut().take() {
            s.send("clear");
            // SAFETY: detach before Bash releases the library.
            unsafe {
                rl_redisplay_function = s.display;
                rl_deprep_term_function = s.deprep;
                for b in s.bindings.into_iter().rev() {
                    rl_bind_keyseq_in_map(b.key.as_ptr(), b.old, b.map);
                }
            }
        }
    });
}

fn apply(reply: &str, before: &str) {
    let Some((point, text)) = reply
        .strip_prefix("edit\t")
        .and_then(|s| s.split_once('\t'))
    else {
        return;
    };
    let Ok(index) = point.parse::<usize>() else {
        return;
    };
    if text.chars().any(char::is_control) || snapshot().as_deref() != Some(before) {
        return;
    }
    let Some(cursor) = text
        .char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .nth(index)
    else {
        return;
    };
    let Ok(new) = CString::new(text) else { return };
    // SAFETY: the previous snapshot still identifies this editor. Use
    // Readline edits so the entire insertion can be undone in one step.
    unsafe {
        rl_begin_undo_group();
        rl_delete_text(0, rl_end);
        rl_point = 0;
        rl_insert_text(new.as_ptr());
        rl_point = cursor as c_int;
        rl_end_undo_group();
    }
    if let Some(after) = snapshot() {
        with_state(|s| s.last = after);
    }
}

unsafe fn dispatch(op: &str, new: Command, count: c_int, key: c_int) -> c_int {
    let map = unsafe { rl_get_keymap() };
    let mut old = None;
    let before = snapshot();
    let answer = with_state(|s| {
        old = s
            .bindings
            .iter()
            .find(|b| b.map == map && std::ptr::fn_addr_eq(b.new, new))
            .and_then(|b| b.old);
        if !s.active {
            return None;
        }
        let line = before.as_ref()?;
        if &s.last != line {
            return None;
        }
        s.ask(&format!("{op}\t{line}"))
    })
    .flatten();
    match (answer.as_deref(), before) {
        (Some("handled"), _) if op != "cancel" || old.is_none() => return 0,
        (Some(edit), Some(line)) if edit.starts_with("edit\t") => {
            apply(edit, &line);
            return 0;
        }
        _ => {}
    }
    // SAFETY: a known native editing function saved at binding time.
    if let Some(old) = old {
        unsafe { old(count, key) }
    } else {
        0
    }
}
macro_rules! command {
    ($name:ident) => {
        unsafe extern "C" fn $name(count: c_int, key: c_int) -> c_int {
            unsafe { dispatch(stringify!($name), $name, count, key) }
        }
    };
}
command!(take);
command!(next);
command!(prev);
command!(cancel);
