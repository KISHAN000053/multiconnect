//! MultiConnect Desktop entry point.

mod state;
mod room;
mod ui_bridge;

use std::cell::RefCell;
use std::rc::Rc;

use slint::ComponentHandle;

use crate::state::DesktopState;
use crate::ui_bridge::{bind_callbacks, sync_state_to_ui, AppWindow};

fn main() -> Result<(), slint::PlatformError> {
    // Allow software-rendering fallback when GPU/OpenGL is unavailable.
    if std::env::var_os("SLINT_BACKEND").is_none() {
        // Default winit backend automatically falls back to software renderer if needed.
    }

    let app = AppWindow::new()?;
    let state = Rc::new(RefCell::new(DesktopState::default()));
    let room_host = Rc::new(RefCell::new(None));

    bind_callbacks(&app, Rc::clone(&state), Rc::clone(&room_host));
    sync_state_to_ui(&app, &state.borrow());

    let timer = slint::Timer::default();
    let app_weak = app.as_weak();
    let timer_state = Rc::clone(&state);
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(1),
        move || {
            let mut s = timer_state.borrow_mut();
            if s.screen == state::Screen::Invite && !s.room_locked && s.invite_expiry_secs > 0 {
                s.tick_invite_expiry(1);
                if let Some(ui) = app_weak.upgrade() {
                    sync_state_to_ui(&ui, &s);
                }
            }
        },
    );

    app.run()
}
