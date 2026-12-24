#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Lobby,
    Locating,
    Priming,
    Playing,
    Paused,
    Ending,
}

impl SessionState {
    pub fn can_transition_to(self, next: Self) -> bool {
        use SessionState::*;
        matches!(
            (self, next),
            (Idle, Lobby)
                | (Lobby, Locating | Priming | Ending)
                | (Locating, Lobby | Priming | Ending)
                | (Priming, Playing | Paused | Ending)
                | (Playing, Paused | Priming | Ending)
                | (Paused, Playing | Priming | Ending)
                | (Ending, Idle)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RoomEpoch(pub u32);

impl RoomEpoch {
    pub fn next(self) -> Self {
        Self(self.0.wrapping_add(1))
    }

    pub fn is_stale(self, active: Self) -> bool {
        self != active
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RoomId(pub [u8; 16]);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackAction {
    Play,
    Pause,
    Seek { target_sample: u64 },
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackCommand {
    pub epoch: RoomEpoch,
    pub generation: u32,
    pub revision: u32,
    pub effective_time_ns: i64,
    pub action: PlaybackAction,
}

impl PlaybackCommand {
    pub fn supersedes(&self, other: &Self) -> bool {
        (self.epoch.0, self.generation, self.revision)
            > (other.epoch.0, other.generation, other.revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_state_transitions_enforce_lifecycle() {
        assert!(SessionState::Idle.can_transition_to(SessionState::Lobby));
        assert!(SessionState::Lobby.can_transition_to(SessionState::Locating));
        assert!(SessionState::Locating.can_transition_to(SessionState::Priming));
        assert!(SessionState::Priming.can_transition_to(SessionState::Playing));
        assert!(SessionState::Playing.can_transition_to(SessionState::Paused));
        assert!(SessionState::Paused.can_transition_to(SessionState::Playing));
        assert!(SessionState::Playing.can_transition_to(SessionState::Ending));
        assert!(SessionState::Ending.can_transition_to(SessionState::Idle));

        assert!(!SessionState::Idle.can_transition_to(SessionState::Playing));
        assert!(!SessionState::Ending.can_transition_to(SessionState::Playing));
    }

    #[test]
    fn playback_command_ordering_by_epoch_generation_revision() {
        let base = PlaybackCommand {
            epoch: RoomEpoch(1),
            generation: 2,
            revision: 3,
            effective_time_ns: 10_000,
            action: PlaybackAction::Play,
        };
        let higher_rev = PlaybackCommand {
            revision: 4,
            ..base
        };
        let higher_gen = PlaybackCommand {
            generation: 3,
            revision: 0,
            ..base
        };
        let higher_epoch = PlaybackCommand {
            epoch: RoomEpoch(2),
            generation: 0,
            revision: 0,
            ..base
        };

        assert!(higher_rev.supersedes(&base));
        assert!(higher_gen.supersedes(&higher_rev));
        assert!(higher_epoch.supersedes(&higher_gen));
        assert!(!base.supersedes(&base));
        assert!(!base.supersedes(&higher_rev));
    }
}
