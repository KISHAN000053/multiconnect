//! Slint UI binding and headless software-renderer verification helpers.

use std::cell::RefCell;
use std::rc::Rc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::state::{
    qr_matrix_for_code, DesktopState, MeasurePhase, RecoverySeverity, Screen, SourceMode,
};
use crate::room::RoomHost;

slint::include_modules!();

/// Synchronize all `DesktopState` fields into the Slint `AppWindow`.
pub fn sync_state_to_ui(ui: &AppWindow, state: &DesktopState) {
    ui.set_screen_index(state.screen.as_index());
    ui.set_screen_title(SharedString::from(state.screen.title()));
    ui.set_is_host(state.is_host);
    ui.set_is_local_movie(state.source_mode == SourceMode::LocalMovie);
    ui.set_source_label(SharedString::from(state.source_mode.label()));

    ui.set_grouped_code(SharedString::from(state.grouped_invite_code()));
    ui.set_expiry_text(SharedString::from(state.invite_expiry_formatted()));
    ui.set_room_locked(state.room_locked);

    let qr_vec: Vec<bool> = qr_matrix_for_code(if state.invite_payload.is_empty() { &state.invite_code_digits } else { &state.invite_payload });
    ui.set_qr_modules(ModelRc::new(VecModel::from(qr_vec)));
    let qr_size = if state.invite_payload.is_empty() { 21 } else { qrcode::QrCode::new(state.invite_payload.as_bytes()).map(|q| q.width() as i32).unwrap_or(21) };
    ui.set_qr_grid_size(qr_size);

    ui.set_join_code_input(SharedString::from(state.join_code_input.as_str()));
    ui.set_join_error_message(SharedString::from(state.join_error.message()));

    let rooms: Vec<DiscoveredRoomItem> = state
        .discovered_rooms
        .iter()
        .map(|r| DiscoveredRoomItem {
            name: SharedString::from(r.name.as_str()),
            host: SharedString::from(r.host.as_str()),
            code_hint: SharedString::from(r.code_hint.as_str()),
            locked: r.locked,
            guest_count: r.guest_count as i32,
        })
        .collect();
    ui.set_discovered_rooms(ModelRc::new(VecModel::from(rooms)));

    let guests: Vec<GuestItem> = state
        .guests
        .iter()
        .map(|g| GuestItem {
            id: g.id as i32,
            number: g.number as i32,
            name: SharedString::from(g.name.as_str()),
            role: SharedString::from(g.role.label()),
            verification: SharedString::from(g.verification.label()),
            offset_ms: g.offset_ms,
            muted: g.muted,
            x_norm: g.x_norm,
            y_norm: g.y_norm,
        })
        .collect();
    ui.set_guests(ModelRc::new(VecModel::from(guests)));
    ui.set_selected_guest_id(state.selected_guest_id.map(|id| id as i32).unwrap_or(-1));

    ui.set_measure_mark(state.measure_mark as i32);
    ui.set_measure_playing_chirp(state.measure_phase == MeasurePhase::PlayingChirp);
    ui.set_measure_instruction(SharedString::from(state.measure_instruction.as_str()));

    ui.set_movie_title(SharedString::from(state.local_movie_title.as_str()));
    ui.set_external_app_name(SharedString::from(state.external_app_name.as_str()));
    ui.set_local_playing(state.local_playing);
    ui.set_local_time_text(SharedString::from(state.local_time_formatted()));

    ui.set_self_guest_role(SharedString::from(state.self_guest_role.label()));
    ui.set_self_guest_offset_ms(state.self_guest_offset_ms);
    ui.set_self_guest_muted(state.self_guest_muted);

    ui.set_recovery_active(state.recovery.active);
    ui.set_recovery_is_error(state.recovery.severity == RecoverySeverity::Error);
    ui.set_recovery_message(SharedString::from(state.recovery.message.as_str()));
    ui.set_recovery_action_label(SharedString::from(state.recovery.action_label.as_str()));
}

/// Bind all Slint callbacks to `DesktopState` transitions.
pub fn bind_callbacks(ui: &AppWindow, state: Rc<RefCell<DesktopState>>, room_host: Rc<RefCell<Option<RoomHost>>>) {
    let ui_weak = ui.as_weak();
    let sync = move |s: &DesktopState| {
        if let Some(app) = ui_weak.upgrade() {
            sync_state_to_ui(&app, s);
        }
    };

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_go_home(move || {
            let mut s = st.borrow_mut();
            s.go_home();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_navigate_to(move |idx| {
            let target = match idx {
                0 => Screen::Home,
                1 => Screen::Invite,
                2 => Screen::Join,
                3 => Screen::Place,
                4 => Screen::Measure,
                5 => Screen::SoundCheck,
                6 => Screen::NowPlaying,
                7 => Screen::GuestPlaying,
                _ => Screen::Home,
            };
            let mut s = st.borrow_mut();
            s.navigate(target);
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let host = Rc::clone(&room_host);
        let sync = sync.clone();
        ui.on_share_external(move || {
            let mut s = st.borrow_mut();
            s.start_share_external();
            match RoomHost::start("Mac host") {
                Ok((room, invite)) => {
                    *host.borrow_mut() = Some(room);
                    s.invite_code_digits = invite.code;
                    s.invite_payload = invite.payload;
                }
                Err(error) => s.trigger_recovery(RecoverySeverity::Error, &format!("Could not open a LAN room: {error}"), "Dismiss"),
            }
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let host = Rc::clone(&room_host);
        let sync = sync.clone();
        ui.on_open_movie(move || {
            let mut s = st.borrow_mut();
            s.start_open_movie();
            match RoomHost::start("Mac host") {
                Ok((room, invite)) => {
                    *host.borrow_mut() = Some(room);
                    s.invite_code_digits = invite.code;
                    s.invite_payload = invite.payload;
                }
                Err(error) => s.trigger_recovery(RecoverySeverity::Error, &format!("Could not open a LAN room: {error}"), "Dismiss"),
            }
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_join_speaker(move || {
            let mut s = st.borrow_mut();
            s.start_join_as_speaker();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_try_demo(move || {
            let mut s = st.borrow_mut();
            s.start_demo();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_toggle_room_lock(move || {
            let mut s = st.borrow_mut();
            s.toggle_room_lock();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_regenerate_code(move || {
            let mut s = st.borrow_mut();
            s.regenerate_invite();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_submit_join_code(move |code| {
            let mut s = st.borrow_mut();
            s.submit_join_code(code.as_str());
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_select_discovered_room(move |idx| {
            if idx >= 0 {
                let mut s = st.borrow_mut();
                s.select_discovered_room(idx as usize);
                sync(&s);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_select_guest(move |id| {
            if id >= 0 {
                let mut s = st.borrow_mut();
                s.select_guest(id as u32);
                sync(&s);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_cycle_guest_role(move |id| {
            if id >= 0 {
                let mut s = st.borrow_mut();
                s.cycle_guest_role(id as u32);
                sync(&s);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_toggle_guest_mute(move |id| {
            if id >= 0 {
                let mut s = st.borrow_mut();
                s.toggle_guest_mute(id as u32);
                sync(&s);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_start_measure(move || {
            let mut s = st.borrow_mut();
            s.start_measure();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_measure_ready(move || {
            let mut s = st.borrow_mut();
            s.measure_ready();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_measure_stop_sounds(move || {
            let mut s = st.borrow_mut();
            s.measure_stop_sounds();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_measure_skip_manual(move || {
            let mut s = st.borrow_mut();
            s.measure_skip_to_manual();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_measure_complete_mark(move |ok| {
            let mut s = st.borrow_mut();
            s.measure_complete_mark(ok);
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_fine_tune_offset(move |id, delta| {
            if id >= 0 {
                let mut s = st.borrow_mut();
                s.fine_tune_offset(id as u32, delta);
                sync(&s);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_start_playback(move || {
            let mut s = st.borrow_mut();
            s.start_playback();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_toggle_local_play_pause(move || {
            let mut s = st.borrow_mut();
            s.toggle_local_play_pause();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_seek_local(move |delta| {
            let mut s = st.borrow_mut();
            s.seek_local(delta);
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_stop_sharing(move || {
            let mut s = st.borrow_mut();
            s.stop_sharing();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_guest_toggle_mute(move || {
            let mut s = st.borrow_mut();
            s.guest_toggle_mute();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_guest_leave(move || {
            let mut s = st.borrow_mut();
            s.guest_leave();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_trigger_demo_recovery(move || {
            let mut s = st.borrow_mut();
            s.trigger_recovery(
                RecoverySeverity::Warning,
                "Speaker #2 drifted by 38 ms; re-aligning clock.",
                "Resync now",
            );
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_retry_recovery(move || {
            let mut s = st.borrow_mut();
            s.retry_recovery();
            sync(&s);
        });
    }

    {
        let st = Rc::clone(&state);
        let sync = sync.clone();
        ui.on_dismiss_recovery(move || {
            let mut s = st.borrow_mut();
            s.dismiss_recovery();
            sync(&s);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::platform::software_renderer::{
        MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType,
    };
    use slint::platform::Platform;
    use slint::PhysicalSize;

    struct HeadlessSoftwarePlatform {
        window: Rc<MinimalSoftwareWindow>,
    }

    impl Platform for HeadlessSoftwarePlatform {
        fn create_window_adapter(
            &self,
        ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
            Ok(self.window.clone())
        }
    }

    #[test]
    fn headless_software_render_1280x800_and_compact_640x800() {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        window.set_size(PhysicalSize::new(1280, 800));
        slint::platform::set_platform(Box::new(HeadlessSoftwarePlatform {
            window: window.clone(),
        }))
        .expect("set headless Slint platform");

        let app = AppWindow::new().expect("create AppWindow");
        let state = Rc::new(RefCell::new(DesktopState::default()));
        bind_callbacks(&app, Rc::clone(&state), Rc::new(RefCell::new(None)));
        sync_state_to_ui(&app, &state.borrow());

        let mut frame = vec![PremultipliedRgbaColor::default(); 1280 * 800];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut frame, 1280);
        });

        // Verify the current cinema background and raised/accent colors appear in the rendered frame.
        let has_obsidian = frame
            .iter()
            .any(|p| p.red == 0x0B && p.green == 0x0F && p.blue == 0x10);
        let has_teal = frame
            .iter()
            .any(|p| p.red == 0xF6 && p.green == 0xB8 && p.blue == 0x4B);
        assert!(has_obsidian, "expected #111416 background pixels");
        assert!(has_teal, "expected #72E5C4 teal primary action pixels");

        // Switch to Demo (Place screen) and test responsive compact width (< 800 px).
        app.invoke_try_demo();
        assert_eq!(app.get_screen_index(), Screen::Place.as_index());

        window.set_size(PhysicalSize::new(640, 800));
        let mut compact_frame = vec![PremultipliedRgbaColor::default(); 640 * 800];
        window.draw_if_needed(|renderer| {
            renderer.render(&mut compact_frame, 640);
        });
        let compact_has_teal = compact_frame
            .iter()
            .any(|p| p.red == 0xF6 && p.green == 0xB8 && p.blue == 0x4B);
        assert!(
            compact_has_teal,
            "expected #72E5C4 pixels in compact stacked layout"
        );
    }
}
