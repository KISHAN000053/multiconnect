//! Pure-Rust UI state machine for MultiConnect Desktop.
//!
//! Keeps all screen transitions, invite code formatting/validation, room
//! placement, 4-mark acoustic measurement, sound-check fine-tuning, playback
//! controls, and recovery banner state deterministic and unit-testable.

use std::fmt;

/// Active screen in the MultiConnect desktop flow (§7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    Home,
    Invite,
    Join,
    Place,
    Measure,
    SoundCheck,
    NowPlaying,
    GuestPlaying,
}

impl Screen {
    /// Human-readable title for the top bar and screen readers.
    pub fn title(self) -> &'static str {
        match self {
            Screen::Home => "Home",
            Screen::Invite => "Invite speakers",
            Screen::Join => "Join a room",
            Screen::Place => "Place speakers",
            Screen::Measure => "Measure room",
            Screen::SoundCheck => "Sound check",
            Screen::NowPlaying => "Now playing",
            Screen::GuestPlaying => "Speaker active",
        }
    }

    /// Integer index used by Slint property bindings.
    pub fn as_index(self) -> i32 {
        match self {
            Screen::Home => 0,
            Screen::Invite => 1,
            Screen::Join => 2,
            Screen::Place => 3,
            Screen::Measure => 4,
            Screen::SoundCheck => 5,
            Screen::NowPlaying => 6,
            Screen::GuestPlaying => 7,
        }
    }
}

/// Host media source mode (§4 / §7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceMode {
    ExternalCapture,
    LocalMovie,
}

impl SourceMode {
    pub fn label(self) -> &'static str {
        match self {
            SourceMode::ExternalCapture => "Share what I'm watching",
            SourceMode::LocalMovie => "Open a movie",
        }
    }
}

/// Spatial role assigned to a speaker in the room.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeakerRole {
    Center,
    Left,
    Right,
    SurroundLeft,
    SurroundRight,
    #[allow(dead_code)]
    Unassigned,
}

impl SpeakerRole {
    pub fn label(self) -> &'static str {
        match self {
            SpeakerRole::Center => "Center",
            SpeakerRole::Left => "Left",
            SpeakerRole::Right => "Right",
            SpeakerRole::SurroundLeft => "Surround L",
            SpeakerRole::SurroundRight => "Surround R",
            SpeakerRole::Unassigned => "Unassigned",
        }
    }

    /// Cycle to the next role when the user clicks/activates the role button.
    pub fn next(self) -> Self {
        match self {
            SpeakerRole::Unassigned => SpeakerRole::Center,
            SpeakerRole::Center => SpeakerRole::Left,
            SpeakerRole::Left => SpeakerRole::Right,
            SpeakerRole::Right => SpeakerRole::SurroundLeft,
            SpeakerRole::SurroundLeft => SpeakerRole::SurroundRight,
            SpeakerRole::SurroundRight => SpeakerRole::Center,
        }
    }
}

/// Acoustic alignment verification state for a speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationState {
    Verified,
    Uncertain,
    #[allow(dead_code)]
    Connecting,
}

impl VerificationState {
    pub fn label(self) -> &'static str {
        match self {
            VerificationState::Verified => "Verified",
            VerificationState::Uncertain => "Uncertain",
            VerificationState::Connecting => "Connecting",
        }
    }
}

/// A connected device (host or guest speaker) in the room.
#[derive(Debug, Clone, PartialEq)]
pub struct GuestDevice {
    pub id: u32,
    pub number: u32,
    pub name: String,
    pub role: SpeakerRole,
    pub verification: VerificationState,
    pub offset_ms: i32,
    pub muted: bool,
    /// Normalized X position on the room map (0.0 left .. 1.0 right).
    pub x_norm: f32,
    /// Normalized Y position on the room map (0.0 screen top .. 1.0 back).
    pub y_norm: f32,
}

/// A room discovered over local mDNS on the Join screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredRoom {
    pub name: String,
    pub host: String,
    pub code_hint: String,
    pub locked: bool,
    pub guest_count: u32,
}

/// Inline join errors with plain-English problem and recovery copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    None,
    InvalidCode,
    ExpiredInvite,
    RoomLocked,
    HostRejected,
    ConnectionFailed,
}

impl JoinError {
    pub fn message(self) -> &'static str {
        match self {
            JoinError::None => "",
            JoinError::InvalidCode => "Enter an 8-digit room code (e.g. 4829-1047) and try again.",
            JoinError::ExpiredInvite => "That invite code has expired. Ask the host for a fresh code.",
            JoinError::RoomLocked => "This room is locked by the host. Ask them to unlock it to join.",
            JoinError::HostRejected => "The host declined the join request. Check the room name and retry.",
            JoinError::ConnectionFailed => "Could not reach the host on local Wi-Fi. Check that both devices are on the same network.",
        }
    }
}

/// Step within the guided 4-mark room measurement flow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurePhase {
    ReadyForMark,
    PlayingChirp,
    ManualFallback,
}

/// Severity for the inline non-blocking recovery banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoverySeverity {
    Warning,
    Error,
}

/// Inline recovery banner state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryBanner {
    pub active: bool,
    pub severity: RecoverySeverity,
    pub message: String,
    pub action_label: String,
}

impl Default for RecoveryBanner {
    fn default() -> Self {
        Self {
            active: false,
            severity: RecoverySeverity::Warning,
            message: String::new(),
            action_label: "Retry".to_string(),
        }
    }
}

/// Top-level desktop UI state machine.
#[derive(Debug, Clone)]
pub struct DesktopState {
    pub screen: Screen,
    pub source_mode: SourceMode,
    pub is_host: bool,
    pub is_demo: bool,

    // Invite state
    pub invite_code_digits: String,
    pub invite_expiry_secs: u32,
    pub room_locked: bool,

    // Join state
    pub join_code_input: String,
    pub join_error: JoinError,
    pub discovered_rooms: Vec<DiscoveredRoom>,

    // Room & speakers
    pub guests: Vec<GuestDevice>,
    pub selected_guest_id: Option<u32>,

    // Measure state (1..=4 marks)
    pub measure_mark: u8,
    pub measure_phase: MeasurePhase,
    pub measure_instruction: String,

    // Sound check / playback state
    pub local_movie_title: String,
    pub local_playing: bool,
    pub local_position_secs: u32,
    pub local_duration_secs: u32,
    pub external_app_name: String,

    // Guest playing state
    pub self_guest_muted: bool,
    pub self_guest_role: SpeakerRole,
    pub self_guest_offset_ms: i32,

    // Recovery banner
    pub recovery: RecoveryBanner,
}

impl Default for DesktopState {
    fn default() -> Self {
        Self {
            screen: Screen::Home,
            source_mode: SourceMode::ExternalCapture,
            is_host: true,
            is_demo: false,
            invite_code_digits: "48291047".to_string(),
            invite_expiry_secs: 120,
            room_locked: false,
            join_code_input: String::new(),
            join_error: JoinError::None,
            discovered_rooms: default_discovered_rooms(),
            guests: default_host_guests(),
            selected_guest_id: Some(1),
            measure_mark: 1,
            measure_phase: MeasurePhase::ReadyForMark,
            measure_instruction: mark_instruction(1).to_string(),
            local_movie_title: "Big_Buck_Bunny_4K_LAN.mkv".to_string(),
            local_playing: true,
            local_position_secs: 42,
            local_duration_secs: 596,
            external_app_name: "Firefox — Cinema Tab".to_string(),
            self_guest_muted: false,
            self_guest_role: SpeakerRole::Right,
            self_guest_offset_ms: 14,
            recovery: RecoveryBanner::default(),
        }
    }
}

impl DesktopState {
    /// Format an 8-digit code as `XXXX-XXXX` for display.
    pub fn grouped_invite_code(&self) -> String {
        format_grouped_code(&self.invite_code_digits)
    }

    /// Format remaining invite seconds as `MM:SS` (tabular digits).
    pub fn invite_expiry_formatted(&self) -> String {
        format_mm_ss(self.invite_expiry_secs)
    }

    /// Format local playback position / duration as `MM:SS / MM:SS`.
    pub fn local_time_formatted(&self) -> String {
        format!(
            "{} / {}",
            format_mm_ss(self.local_position_secs),
            format_mm_ss(self.local_duration_secs)
        )
    }

    /// Start "Share what I'm watching" flow.
    pub fn start_share_external(&mut self) {
        self.is_host = true;
        self.is_demo = false;
        self.source_mode = SourceMode::ExternalCapture;
        self.invite_expiry_secs = 120;
        self.room_locked = false;
        self.guests = default_host_guests();
        self.selected_guest_id = Some(1);
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Invite;
    }

    /// Start "Open a movie" flow.
    pub fn start_open_movie(&mut self) {
        self.is_host = true;
        self.is_demo = false;
        self.source_mode = SourceMode::LocalMovie;
        self.invite_expiry_secs = 120;
        self.room_locked = false;
        self.guests = default_host_guests();
        self.selected_guest_id = Some(1);
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Invite;
    }

    /// Start "Join as speaker" flow.
    pub fn start_join_as_speaker(&mut self) {
        self.is_host = false;
        self.is_demo = false;
        self.join_error = JoinError::None;
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Join;
    }

    /// Start interactive offline demo room with pre-populated speakers.
    pub fn start_demo(&mut self) {
        self.is_host = true;
        self.is_demo = true;
        self.source_mode = SourceMode::LocalMovie;
        self.guests = demo_guests();
        self.selected_guest_id = Some(1);
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Place;
    }

    /// Return to Home screen.
    pub fn go_home(&mut self) {
        self.recovery = RecoveryBanner::default();
        self.join_error = JoinError::None;
        self.screen = Screen::Home;
    }

    /// Navigate directly to a screen (e.g. from top bar or back button).
    pub fn navigate(&mut self, target: Screen) {
        self.screen = target;
    }

    pub fn toggle_room_lock(&mut self) {
        self.room_locked = !self.room_locked;
    }

    pub fn regenerate_invite(&mut self) {
        // Deterministic rotation for offline UI; transport layer supplies CSPRNG in integration.
        let next = match self.invite_code_digits.as_str() {
            "48291047" => "73159204",
            "73159204" => "61904823",
            _ => "48291047",
        };
        self.invite_code_digits = next.to_string();
        self.invite_expiry_secs = 120;
    }

    pub fn tick_invite_expiry(&mut self, elapsed_secs: u32) {
        self.invite_expiry_secs = self.invite_expiry_secs.saturating_sub(elapsed_secs);
    }

    /// Validate and submit a join code or room selection.
    pub fn submit_join_code(&mut self, raw: &str) {
        self.join_code_input = raw.to_string();
        let digits = normalize_code_digits(raw);
        if digits.len() != 8 {
            self.join_error = JoinError::InvalidCode;
            return;
        }
        if digits == "00000000" {
            self.join_error = JoinError::ExpiredInvite;
            return;
        }
        if digits == "99999999" {
            self.join_error = JoinError::RoomLocked;
            return;
        }
        if digits == "11111111" {
            self.join_error = JoinError::HostRejected;
            return;
        }
        if digits == "22222222" {
            self.join_error = JoinError::ConnectionFailed;
            return;
        }
        self.join_error = JoinError::None;
        self.is_host = false;
        self.self_guest_muted = false;
        self.screen = Screen::GuestPlaying;
    }

    pub fn select_discovered_room(&mut self, index: usize) {
        if let Some(room) = self.discovered_rooms.get(index).cloned() {
            if room.locked {
                self.join_error = JoinError::RoomLocked;
            } else {
                self.join_error = JoinError::None;
                self.join_code_input = room.code_hint.clone();
                self.is_host = false;
                self.self_guest_muted = false;
                self.screen = Screen::GuestPlaying;
            }
        }
    }

    pub fn select_guest(&mut self, id: u32) {
        self.selected_guest_id = Some(id);
    }

    pub fn cycle_guest_role(&mut self, id: u32) {
        if let Some(g) = self.guests.iter_mut().find(|g| g.id == id) {
            g.role = g.role.next();
        }
    }

    pub fn toggle_guest_mute(&mut self, id: u32) {
        if let Some(g) = self.guests.iter_mut().find(|g| g.id == id) {
            g.muted = !g.muted;
        }
    }

    /// Add a newly admitted guest speaker before placement/measurement.
    #[allow(dead_code)]
    pub fn add_pending_guest(&mut self, name: impl Into<String>) -> u32 {
        let next_id = self.guests.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        let next_num = self.guests.len() as u32 + 1;
        self.guests.push(GuestDevice {
            id: next_id,
            number: next_num,
            name: name.into(),
            role: SpeakerRole::Unassigned,
            verification: VerificationState::Connecting,
            offset_ms: 0,
            muted: false,
            x_norm: 0.50,
            y_norm: 0.72,
        });
        next_id
    }

    /// Begin or advance the 4-mark room measurement flow.
    pub fn start_measure(&mut self) {
        self.measure_mark = 1;
        self.measure_phase = MeasurePhase::ReadyForMark;
        self.measure_instruction = mark_instruction(1).to_string();
        self.screen = Screen::Measure;
    }

    pub fn measure_ready(&mut self) {
        self.measure_phase = MeasurePhase::PlayingChirp;
        self.measure_instruction = format!(
            "Playing alignment chirp for mark {} of 4. Hold devices still.",
            self.measure_mark
        );
    }

    pub fn measure_stop_sounds(&mut self) {
        self.measure_phase = MeasurePhase::ReadyForMark;
        self.measure_instruction =
            format!("Sounds stopped. {}", mark_instruction(self.measure_mark));
    }

    /// Complete the current mark (with confidence check) and advance or finish.
    pub fn measure_complete_mark(&mut self, confidence_ok: bool) {
        if !confidence_ok {
            // Mark the latest non-host guest as Uncertain so Sound Check highlights it.
            if let Some(g) = self.guests.last_mut() {
                g.verification = VerificationState::Uncertain;
            }
        }
        if self.measure_mark < 4 {
            self.measure_mark += 1;
            self.measure_phase = MeasurePhase::ReadyForMark;
            self.measure_instruction = mark_instruction(self.measure_mark).to_string();
        } else {
            self.screen = Screen::SoundCheck;
        }
    }

    pub fn measure_skip_to_manual(&mut self) {
        self.measure_phase = MeasurePhase::ManualFallback;
        self.screen = Screen::SoundCheck;
    }

    /// Fine-tune a speaker's seat-arrival offset in milliseconds (clamped ±150 ms).
    pub fn fine_tune_offset(&mut self, id: u32, delta_ms: i32) {
        if let Some(g) = self.guests.iter_mut().find(|g| g.id == id) {
            g.offset_ms = (g.offset_ms + delta_ms).clamp(-150, 150);
            g.verification = VerificationState::Verified;
        }
    }

    pub fn start_playback(&mut self) {
        self.screen = Screen::NowPlaying;
    }

    pub fn toggle_local_play_pause(&mut self) {
        if self.source_mode == SourceMode::LocalMovie {
            self.local_playing = !self.local_playing;
        }
    }

    pub fn seek_local(&mut self, delta_secs: i32) {
        if self.source_mode == SourceMode::LocalMovie {
            let next = (self.local_position_secs as i32 + delta_secs)
                .clamp(0, self.local_duration_secs as i32);
            self.local_position_secs = next as u32;
        }
    }

    pub fn stop_sharing(&mut self) {
        self.local_playing = false;
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Home;
    }

    pub fn guest_toggle_mute(&mut self) {
        self.self_guest_muted = !self.self_guest_muted;
    }

    pub fn guest_leave(&mut self) {
        self.recovery = RecoveryBanner::default();
        self.screen = Screen::Home;
    }

    pub fn trigger_recovery(
        &mut self,
        severity: RecoverySeverity,
        message: &str,
        action_label: &str,
    ) {
        self.recovery = RecoveryBanner {
            active: true,
            severity,
            message: message.to_string(),
            action_label: action_label.to_string(),
        };
    }

    pub fn retry_recovery(&mut self) {
        self.recovery.active = false;
    }

    pub fn dismiss_recovery(&mut self) {
        self.recovery.active = false;
    }
}

/// Format an 8-digit string into `XXXX-XXXX`.
pub fn format_grouped_code(raw: &str) -> String {
    let digits = normalize_code_digits(raw);
    if digits.len() == 8 {
        format!("{}-{}", &digits[0..4], &digits[4..8])
    } else {
        digits
    }
}

/// Extract ASCII digits from user code input (ignoring spaces and dashes).
pub fn normalize_code_digits(raw: &str) -> String {
    raw.chars().filter(|c| c.is_ascii_digit()).collect()
}

/// Format seconds as `MM:SS`.
pub fn format_mm_ss(total_secs: u32) -> String {
    let mins = total_secs / 60;
    let secs = total_secs % 60;
    format!("{mins:02}:{secs:02}")
}

/// Generate a deterministic 21×21 QR-style boolean matrix for offline display.
pub fn qr_matrix_for_code(code: &str) -> Vec<bool> {
    const SIZE: usize = 21;
    let mut grid = vec![false; SIZE * SIZE];

    let mut draw_finder = |ox: usize, oy: usize| {
        for dy in 0..7 {
            for dx in 0..7 {
                let border = dx == 0 || dx == 6 || dy == 0 || dy == 6;
                let center = (2..=4).contains(&dx) && (2..=4).contains(&dy);
                grid[(oy + dy) * SIZE + (ox + dx)] = border || center;
            }
        }
    };

    draw_finder(0, 0);
    draw_finder(SIZE - 7, 0);
    draw_finder(0, SIZE - 7);

    let seed: u64 = code.bytes().fold(0x9E37_79B9_7F4A_7C15_u64, |acc, b| {
        acc.wrapping_mul(131).wrapping_add(b as u64)
    });

    for y in 0..SIZE {
        for x in 0..SIZE {
            let in_tl = x < 8 && y < 8;
            let in_tr = x >= SIZE - 8 && y < 8;
            let in_bl = x < 8 && y >= SIZE - 8;
            if in_tl || in_tr || in_bl {
                continue;
            }
            let hash = seed
                ^ ((x as u64).wrapping_mul(0x517cc1b727220a95))
                ^ ((y as u64).wrapping_mul(0x94d049bb133111eb));
            grid[y * SIZE + x] = (hash.rotate_left(((x + y) % 17) as u32) & 1) == 1;
        }
    }

    grid
}

fn mark_instruction(mark: u8) -> &'static str {
    match mark {
        1 => "Place your phone at the viewing seat facing the screen, then select I'm ready.",
        2 => "Hold the seat device 30 cm to the left of the center line, then select I'm ready.",
        3 => "Hold the seat device 30 cm to the right of the center line, then select I'm ready.",
        _ => "Hold the seat device slightly behind the seating row, then select I'm ready.",
    }
}

fn default_host_guests() -> Vec<GuestDevice> {
    vec![
        GuestDevice {
            id: 1,
            number: 1,
            name: "Host Laptop (This Mac)".to_string(),
            role: SpeakerRole::Center,
            verification: VerificationState::Verified,
            offset_ms: 0,
            muted: false,
            x_norm: 0.50,
            y_norm: 0.22,
        },
        GuestDevice {
            id: 2,
            number: 2,
            name: "Kishan's Pixel 8".to_string(),
            role: SpeakerRole::Left,
            verification: VerificationState::Verified,
            offset_ms: 12,
            muted: false,
            x_norm: 0.22,
            y_norm: 0.34,
        },
        GuestDevice {
            id: 3,
            number: 3,
            name: "Aarav's ThinkPad".to_string(),
            role: SpeakerRole::Right,
            verification: VerificationState::Uncertain,
            offset_ms: 18,
            muted: false,
            x_norm: 0.78,
            y_norm: 0.34,
        },
    ]
}

fn demo_guests() -> Vec<GuestDevice> {
    let mut list = default_host_guests();
    list.push(GuestDevice {
        id: 4,
        number: 4,
        name: "Maya's iPhone".to_string(),
        role: SpeakerRole::SurroundLeft,
        verification: VerificationState::Verified,
        offset_ms: -8,
        muted: false,
        x_norm: 0.26,
        y_norm: 0.78,
    });
    list
}

fn default_discovered_rooms() -> Vec<DiscoveredRoom> {
    vec![
        DiscoveredRoom {
            name: "Hostel 4B Projector".to_string(),
            host: "192.168.1.42".to_string(),
            code_hint: "4829-1047".to_string(),
            locked: false,
            guest_count: 3,
        },
        DiscoveredRoom {
            name: "Living Room TV".to_string(),
            host: "192.168.1.88".to_string(),
            code_hint: "9999-9999".to_string(),
            locked: true,
            guest_count: 2,
        },
    ]
}

impl fmt::Display for SpeakerRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_code_formatting_and_normalization() {
        assert_eq!(format_grouped_code("48291047"), "4829-1047");
        assert_eq!(format_grouped_code("4829-1047"), "4829-1047");
        assert_eq!(normalize_code_digits("4829 1047"), "48291047");
        assert_eq!(format_mm_ss(120), "02:00");
        assert_eq!(format_mm_ss(59), "00:59");
    }

    #[test]
    fn home_entry_flows_transition_correctly() {
        let mut s = DesktopState::default();
        assert_eq!(s.screen, Screen::Home);

        s.start_share_external();
        assert_eq!(s.screen, Screen::Invite);
        assert_eq!(s.source_mode, SourceMode::ExternalCapture);

        s.start_open_movie();
        assert_eq!(s.screen, Screen::Invite);
        assert_eq!(s.source_mode, SourceMode::LocalMovie);

        s.start_join_as_speaker();
        assert_eq!(s.screen, Screen::Join);
        assert!(!s.is_host);

        s.start_demo();
        assert_eq!(s.screen, Screen::Place);
        assert!(s.is_demo);
        assert_eq!(s.guests.len(), 4);
    }

    #[test]
    fn invite_lock_expiry_and_regenerate() {
        let mut s = DesktopState::default();
        s.start_share_external();
        let initial = s.grouped_invite_code();
        assert!(!s.room_locked);
        s.toggle_room_lock();
        assert!(s.room_locked);

        s.tick_invite_expiry(45);
        assert_eq!(s.invite_expiry_secs, 75);
        assert_eq!(s.invite_expiry_formatted(), "01:15");

        s.regenerate_invite();
        assert_ne!(s.grouped_invite_code(), initial);
        assert_eq!(s.invite_expiry_secs, 120);
    }

    #[test]
    fn join_validation_and_error_states() {
        let mut s = DesktopState::default();
        s.start_join_as_speaker();

        s.submit_join_code("123");
        assert_eq!(s.join_error, JoinError::InvalidCode);
        assert_eq!(s.screen, Screen::Join);

        s.submit_join_code("0000-0000");
        assert_eq!(s.join_error, JoinError::ExpiredInvite);

        s.submit_join_code("9999-9999");
        assert_eq!(s.join_error, JoinError::RoomLocked);

        s.submit_join_code("1111-1111");
        assert_eq!(s.join_error, JoinError::HostRejected);

        s.submit_join_code("2222-2222");
        assert_eq!(s.join_error, JoinError::ConnectionFailed);

        s.submit_join_code("4829-1047");
        assert_eq!(s.join_error, JoinError::None);
        assert_eq!(s.screen, Screen::GuestPlaying);
    }

    #[test]
    fn measure_four_marks_and_sound_check_fine_tune() {
        let mut s = DesktopState::default();
        s.start_measure();
        assert_eq!(s.screen, Screen::Measure);
        assert_eq!(s.measure_mark, 1);

        s.measure_ready();
        assert_eq!(s.measure_phase, MeasurePhase::PlayingChirp);
        s.measure_stop_sounds();
        assert_eq!(s.measure_phase, MeasurePhase::ReadyForMark);

        s.measure_complete_mark(true);
        assert_eq!(s.measure_mark, 2);
        s.measure_complete_mark(true);
        assert_eq!(s.measure_mark, 3);
        s.measure_complete_mark(false);
        assert_eq!(s.measure_mark, 4);
        s.measure_complete_mark(true);
        assert_eq!(s.screen, Screen::SoundCheck);

        // Last guest became Uncertain from low-confidence mark 3; fine-tuning verifies it.
        let last_id = s.guests.last().unwrap().id;
        assert_eq!(
            s.guests.last().unwrap().verification,
            VerificationState::Uncertain
        );
        s.fine_tune_offset(last_id, -5);
        assert_eq!(
            s.guests.last().unwrap().verification,
            VerificationState::Verified
        );
        assert_eq!(s.guests.last().unwrap().offset_ms, 13);
    }

    #[test]
    fn measure_skip_to_manual_transitions_to_sound_check() {
        let mut s = DesktopState::default();
        s.start_measure();
        s.measure_skip_to_manual();
        assert_eq!(s.measure_phase, MeasurePhase::ManualFallback);
        assert_eq!(s.screen, Screen::SoundCheck);
    }

    #[test]
    fn playback_external_vs_local_and_guest_controls() {
        let mut s = DesktopState::default();
        s.start_share_external();
        s.start_playback();
        assert_eq!(s.screen, Screen::NowPlaying);
        let pos_before = s.local_position_secs;
        s.seek_local(10);
        // External capture ignores local seek.
        assert_eq!(s.local_position_secs, pos_before);

        s.start_open_movie();
        s.start_playback();
        s.seek_local(10);
        assert_eq!(s.local_position_secs, pos_before + 10);
        s.toggle_local_play_pause();
        assert!(!s.local_playing);
        s.stop_sharing();
        assert_eq!(s.screen, Screen::Home);

        s.submit_join_code("4829-1047");
        assert_eq!(s.screen, Screen::GuestPlaying);
        s.guest_toggle_mute();
        assert!(s.self_guest_muted);
        s.guest_leave();
        assert_eq!(s.screen, Screen::Home);
    }

    #[test]
    fn recovery_banner_and_qr_matrix() {
        let mut s = DesktopState::default();
        s.trigger_recovery(
            RecoverySeverity::Warning,
            "Speaker #2 drifted by 45 ms; re-syncing clock.",
            "Resync now",
        );
        assert!(s.recovery.active);
        s.retry_recovery();
        assert!(!s.recovery.active);

        let qr = qr_matrix_for_code("48291047");
        assert_eq!(qr.len(), 21 * 21);
        // Top-left finder corner must be filled.
        assert!(qr[0]);

        let id = s.add_pending_guest("Friend's Phone");
        assert_eq!(s.guests.last().unwrap().role, SpeakerRole::Unassigned);
        assert_eq!(
            s.guests.last().unwrap().verification,
            VerificationState::Connecting
        );
        s.cycle_guest_role(id);
        assert_eq!(s.guests.last().unwrap().role, SpeakerRole::Center);
    }
}
