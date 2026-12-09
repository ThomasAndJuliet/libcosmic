//! A client may keep the event loop's Wayland connection after the loop
//! exits, so closing the socket no longer destroys the windows the
//! application dropped last. The event loop must send their destruction
//! itself.
//!
//! The test runs a headless Weston and reads the requests Weston receives
//! from its protocol log. It is skipped when `weston` is not installed,
//! unless `WINIT_REQUIRE_WESTON_TESTS=1`.

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use sctk::reexports::client::{Connection, Proxy};
use winit_core::application::ApplicationHandler;
use winit_core::event::WindowEvent;
use winit_core::event_loop::ActiveEventLoop;
use winit_core::window::{Window as CoreWindow, WindowAttributes, WindowId};
use winit_wayland::{EventLoop, Window};

struct Weston {
    child: Child,
    runtime_dir: PathBuf,
    log: PathBuf,
    socket: PathBuf,
}

impl Weston {
    fn start() -> Option<Self> {
        let required = std::env::var_os("WINIT_REQUIRE_WESTON_TESTS").is_some_and(|v| v == "1");
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let runtime_dir =
            std::env::temp_dir().join(format!("winit-weston-{}-{nonce}", std::process::id()));
        fs::create_dir(&runtime_dir).unwrap();
        fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700)).unwrap();
        let log = runtime_dir.join("weston.log");
        let socket = runtime_dir.join("wayland-test");

        let child = match Command::new("weston")
            .args([
                "--backend=headless",
                "--renderer=noop",
                "--no-config",
                "--idle-time=0",
                "--socket=wayland-test",
                "--logger-scopes=log,proto",
            ])
            .arg(format!("--log={}", log.display()))
            .env("XDG_RUNTIME_DIR", &runtime_dir)
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => child,
            Err(err) if !required => {
                eprintln!("skipping: cannot start weston: {err}");
                let _ = fs::remove_dir_all(&runtime_dir);
                return None;
            },
            Err(err) => panic!("cannot start weston: {err}"),
        };
        let weston = Self { child, runtime_dir, log, socket };

        let deadline = Instant::now() + Duration::from_secs(10);
        while !weston.socket.exists() {
            assert!(Instant::now() < deadline, "weston did not create its socket");
            std::thread::sleep(Duration::from_millis(20));
        }
        Some(weston)
    }

    /// Weston's state and its protocol log, for a failure message.
    fn report(&mut self) -> String {
        let status = match self.child.try_wait() {
            Ok(Some(status)) => format!("weston exited: {status}"),
            Ok(None) => "weston is running".to_owned(),
            Err(err) => format!("weston's state is unknown: {err}"),
        };
        format!("{status}\n{}", read(&self.log))
    }

    /// Waits until Weston's log shows it receiving `request` from this process.
    fn received(&self, request: &str) -> bool {
        let client = format!("(PID {}) rq ", std::process::id());
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let log = read(&self.log);
            if log.lines().any(|line| line.contains(&client) && line.ends_with(request)) {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Weston {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.runtime_dir);
    }
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

/// Holds its window until it is dropped, like an Iced application whose
/// windows go away after the event loop has returned.
struct App {
    window: Option<Box<dyn CoreWindow>>,
    retained: Rc<RefCell<Option<(Connection, u32)>>>,
}

impl ApplicationHandler for App {
    fn can_create_surfaces(&mut self, event_loop: &dyn ActiveEventLoop) {
        let window = event_loop
            .create_window(WindowAttributes::default().with_title("retained connection"))
            .expect("create window");
        let surface = window.cast_ref::<Window>().expect("Wayland window").surface();
        let backend = surface.backend().upgrade().expect("live connection");
        *self.retained.borrow_mut() =
            Some((Connection::from_backend(backend), surface.id().protocol_id()));
        self.window = Some(window);
        event_loop.exit();
    }

    fn window_event(&mut self, _: &dyn ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}

#[test]
fn windows_dropped_after_the_loop_are_destroyed_while_the_connection_is_retained() {
    let Some(mut weston) = Weston::start() else { return };
    // SAFETY: this is the only test in this binary, and no other thread of
    // it reads the environment.
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", &weston.socket);
        std::env::remove_var("WAYLAND_SOCKET");
    }

    let retained = Rc::new(RefCell::new(None));
    let mut event_loop = EventLoop::new().expect("connect to weston");
    let mut app = App { window: None, retained: retained.clone() };
    event_loop.run_app_on_demand(&mut app).expect("run app");

    let (connection, surface) = retained.borrow_mut().take().expect("window was created");
    let created = format!(".create_surface(new id wl_surface@{surface})");
    assert!(
        weston.received(&created),
        "weston's protocol log does not show `{created}`:\n{}",
        weston.report(),
    );

    // The order of `winit::event_loop::EventLoop::run_app`: the application,
    // and with it its windows, goes before the event loop.
    drop(app);
    drop(event_loop);

    let destroyed = format!("wl_surface@{surface}.destroy()");
    assert!(
        weston.received(&destroyed),
        "weston never received `{destroyed}` while the connection was retained:\n{}",
        weston.report(),
    );
    drop(connection);
}
