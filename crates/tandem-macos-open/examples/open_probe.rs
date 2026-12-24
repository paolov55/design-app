//! Test app for packaging/macos/test-file-open.sh. For every file macOS asks it
//! to open it writes `<file>.received`, and it quits after two files.

#[cfg(target_os = "macos")]
fn main() {
    use std::time::{Duration, Instant};
    use winit::application::ApplicationHandler;
    use winit::event::WindowEvent;
    use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
    use winit::window::WindowId;

    struct Probe {
        received: usize,
        deadline: Instant,
    }

    impl ApplicationHandler for Probe {
        fn resumed(&mut self, _: &ActiveEventLoop) {}

        fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}

        fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
            for path in tandem_macos_open::take_opened_files() {
                let mut marker = path.into_os_string();
                marker.push(".received");
                if std::fs::write(&marker, "ok").is_ok() {
                    self.received += 1;
                }
            }
            if self.received >= 2 || Instant::now() > self.deadline {
                event_loop.exit();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
        }
    }

    tandem_macos_open::install();
    let event_loop = EventLoop::new().expect("event loop");
    let mut probe = Probe {
        received: 0,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    event_loop.run_app(&mut probe).expect("run");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("open_probe only does something on macOS");
}
