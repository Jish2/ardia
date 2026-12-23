use std::ffi::{CString, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use ardia_engine::engine_api::*;

use super::note;

pub(super) const SURFACE_KIND: u32 = ARDIA_ENGINE_SURFACE_X11;
pub(super) const WATCH_FD: Option<WatchFdFn> = Some(watch_fd);
pub(super) const UNWATCH_FD: Option<UnwatchFdFn> = Some(unwatch_fd);
pub(super) const DISPLAY: Option<DisplayFn> = Some(display);

type Watch = (u64, i32, u32, FdReadyFn, usize);
static WATCHES: Mutex<Vec<Watch>> = Mutex::new(Vec::new());
static NEXT_WATCH: AtomicU64 = AtomicU64::new(1);

unsafe extern "C" fn watch_fd(
    fd: i32,
    interest: u32,
    ready: FdReadyFn,
    context: *mut c_void,
) -> u64 {
    note("watchFd");
    let id = NEXT_WATCH.fetch_add(1, Ordering::Relaxed);
    WATCHES
        .lock()
        .unwrap()
        .push((id, fd, interest, ready, context as usize));
    id
}

unsafe extern "C" fn unwatch_fd(watch: u64) {
    note("unwatchFd");
    WATCHES.lock().unwrap().retain(|(id, ..)| *id != watch);
}

unsafe extern "C" fn display() -> *const ArdiaEngineDisplay {
    use std::sync::OnceLock;
    struct Shared(ArdiaEngineDisplay);
    unsafe impl Send for Shared {}
    unsafe impl Sync for Shared {}
    static DISPLAY: OnceLock<Shared> = OnceLock::new();
    static NAME: OnceLock<CString> = OnceLock::new();
    let name = NAME.get_or_init(|| {
        CString::new(std::env::var("DISPLAY").unwrap_or_default()).unwrap_or_default()
    });
    &DISPLAY
        .get_or_init(|| {
            Shared(ArdiaEngineDisplay {
                size: std::mem::size_of::<ArdiaEngineDisplay>() as u32,
                kind: SURFACE_KIND,
                name: name.as_ptr(),
                native_display: std::ptr::null_mut(),
            })
        })
        .0
}

pub(super) fn assert_no_watches() {
    assert!(
        WATCHES.lock().unwrap().is_empty(),
        "stop unwatches every fd"
    );
}

pub(super) fn check_pre_translate(library: &libloading::Library) {
    assert!(
        unsafe { library.get::<ArdiaAppPreTranslateMessageFn>(b"ArdiaAppPreTranslateMessage\0") }
            .is_err(),
        "pre-translate is a Windows export"
    );
}

pub(super) fn pump_events() {
    let watches: Vec<Watch> = WATCHES.lock().unwrap().clone();
    let mut fds: Vec<libc::pollfd> = watches
        .iter()
        .map(|(_, fd, interest, ..)| libc::pollfd {
            fd: *fd,
            events: if interest & ARDIA_ENGINE_FD_WRITABLE != 0 {
                libc::POLLIN | libc::POLLOUT
            } else {
                libc::POLLIN
            },
            revents: 0,
        })
        .collect();
    let ready = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, 5) };
    if ready <= 0 {
        return;
    }
    for (pollfd, (id, fd, _, callback, context)) in fds.iter().zip(watches) {
        let live = WATCHES.lock().unwrap().iter().any(|(w, ..)| *w == id);
        if pollfd.revents != 0 && live {
            let mut conditions = 0;
            if pollfd.revents & libc::POLLIN != 0 {
                conditions |= ARDIA_ENGINE_FD_READABLE;
            }
            if pollfd.revents & libc::POLLOUT != 0 {
                conditions |= ARDIA_ENGINE_FD_WRITABLE;
            }
            unsafe { callback(context as *mut c_void, fd, conditions) };
        }
    }
}

pub(super) fn resize_natively(window: u64, width: u32, height: u32) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConfigureWindowAux, ConnectionExt};
    let (connection, _) = x11rb::connect(None).expect("an X connection for the resize");
    connection
        .configure_window(
            window.try_into().unwrap(),
            &ConfigureWindowAux::new().width(width).height(height),
        )
        .expect("send the resize")
        .check()
        .expect("resize succeeded");
    connection.flush().expect("flush the resize");
}

pub(super) fn client_size(window: u64) -> [f64; 2] {
    use x11rb::protocol::xproto::ConnectionExt;
    let (connection, _) = x11rb::connect(None).expect("an X connection for the client size");
    let geometry = connection
        .get_geometry(window.try_into().unwrap())
        .expect("request the client size")
        .reply()
        .expect("read the client size");
    [f64::from(geometry.width), f64::from(geometry.height)]
}

pub(super) fn shown_window(title: &str) -> Option<u64> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt, MapState};
    let (connection, screen) = x11rb::connect(None).expect("an X connection to look for a window");
    let mut waiting = vec![connection.setup().roots[screen].root];
    while let Some(window) = waiting.pop() {
        let name = connection
            .get_property(false, window, AtomEnum::WM_NAME, AtomEnum::ANY, 0, 64)
            .ok()
            .and_then(|asked| asked.reply().ok())
            .map(|reply| reply.value)
            .unwrap_or_default();
        let shown = || {
            connection
                .get_window_attributes(window)
                .ok()
                .and_then(|asked| asked.reply().ok())
                .is_some_and(|attributes| attributes.map_state == MapState::VIEWABLE)
        };
        if name == title.as_bytes() && shown() {
            return Some(u64::from(window));
        }
        if let Some(tree) = connection
            .query_tree(window)
            .ok()
            .and_then(|asked| asked.reply().ok())
        {
            waiting.extend(tree.children);
        }
    }
    None
}

pub(super) fn press_down_then_enter(window: u64) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, InputFocus, KEY_PRESS_EVENT, KEY_RELEASE_EVENT,
    };
    use x11rb::protocol::xtest::ConnectionExt as _;
    const DOWN: u32 = 0xff54;
    const RETURN: u32 = 0xff0d;
    let window = u32::try_from(window).expect("an XID fits 32 bits");
    let (connection, _) = x11rb::connect(None).expect("an X connection for the keys");
    connection
        .set_input_focus(InputFocus::PARENT, window, x11rb::CURRENT_TIME)
        .expect("focus the dialog")
        .check()
        .expect("the dialog took the focus");
    super::pump_until("the dialog to have the keyboard", 10, || {
        connection.get_input_focus().unwrap().reply().unwrap().focus == window
    });
    let setup = connection.setup();
    let first = setup.min_keycode;
    let count = setup.max_keycode - first + 1;
    let map = connection
        .get_keyboard_mapping(first, count)
        .expect("ask for the keys")
        .reply()
        .expect("the keys");
    for keysym in [DOWN, RETURN] {
        let row = map
            .keysyms
            .chunks(usize::from(map.keysyms_per_keycode))
            .position(|row| row.contains(&keysym))
            .expect("the keyboard has the key");
        let code = first + u8::try_from(row).unwrap();
        for kind in [KEY_PRESS_EVENT, KEY_RELEASE_EVENT] {
            connection
                .xtest_fake_input(kind, code, x11rb::CURRENT_TIME, x11rb::NONE, 0, 0, 0)
                .expect("send the key")
                .check()
                .expect("the key was sent");
        }
    }
    connection.flush().expect("flush the keys");
}

pub(super) fn close_natively(window: u64) {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask};
    let (connection, _) = x11rb::connect(None).expect("an X connection for the close");
    let atom = |name: &[u8]| {
        connection
            .intern_atom(false, name)
            .expect("intern")
            .reply()
            .expect("an atom")
            .atom
    };
    let protocols = atom(b"WM_PROTOCOLS");
    let delete = atom(b"WM_DELETE_WINDOW");
    let window = u32::try_from(window).expect("an XID fits 32 bits");
    let event = ClientMessageEvent::new(32, window, protocols, [delete, 0, 0, 0, 0]);
    connection
        .send_event(false, window, EventMask::NO_EVENT, event)
        .expect("send the close")
        .check()
        .expect("the close was sent");
    connection.flush().expect("flush the close");
}

pub(super) fn unresolved_imports(_: &std::path::Path) -> String {
    String::new()
}

pub(super) unsafe fn load_like_the_engine(
    path: &std::path::Path,
) -> Result<libloading::Library, libloading::Error> {
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};
    unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }.map(Into::into)
}
