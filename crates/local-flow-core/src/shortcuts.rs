use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// Actions bindable to keyboard or mouse shortcuts (matching Wispr Flow).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutAction {
    PushToTalk,
    HandsFree,
    CommandMode,
    Dismiss,
    PasteLastText,
    CopyLastText,
    OpenMeetingRecorder,
    Polish,
    PolishPrompt1,
    ViewDiff,
    ToggleTranslation,
}

/// Events emitted by the shortcut state machine to the orchestrator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutEvent {
    StartPushToTalk,
    StopPushToTalk,
    ToggleHandsFree,
    StartCommandMode,
    StopCommandMode,
    CancelActive,
    PasteLastText,
    CopyLastText,
    TriggerNotetaker,
    TriggerPolish,
    TriggerCustomPolish,
    ViewDiff,
    ToggleTranslation,
}

/// Pure deterministic state machine supporting:
/// - Push-to-Talk hold/release
/// - Double-tap Push-to-Talk within 500ms -> Hands-Free lock
/// - Triple-tap Push-to-Talk -> Start/Open Notetaker
/// - Escape -> Cancel
/// - Dedicated chord combos (e.g. Ctrl+Win+Space, Alt+Shift+Z, Alt+1)
#[derive(Debug)]
pub struct ShortcutStateMachine {
    bindings: Vec<(ShortcutAction, HashSet<String>)>,
    pressed_keys: HashSet<String>,
    active_ptt: bool,
    hands_free_locked: bool,
    active_command: bool,
    last_ptt_tap_ms: Option<i64>,
    ptt_tap_count: u8,
    triple_tap_notetaker_enabled: bool,
}

impl ShortcutStateMachine {
    pub fn new(entries: &[crate::ShortcutEntry], triple_tap_notetaker_enabled: bool) -> Self {
        let bindings = entries
            .iter()
            .filter(|e| !e.keys.is_empty())
            .map(|e| (e.action, e.keys.iter().cloned().collect()))
            .collect();
        Self {
            bindings,
            pressed_keys: HashSet::new(),
            active_ptt: false,
            hands_free_locked: false,
            active_command: false,
            last_ptt_tap_ms: None,
            ptt_tap_count: 0,
            triple_tap_notetaker_enabled,
        }
    }

    pub fn update_bindings(&mut self, entries: &[crate::ShortcutEntry], triple_tap: bool) {
        self.bindings = entries
            .iter()
            .filter(|e| !e.keys.is_empty())
            .map(|e| (e.action, e.keys.iter().cloned().collect()))
            .collect();
        self.triple_tap_notetaker_enabled = triple_tap;
        self.reset_pressed_keys();
    }

    /// Clear any tracked key-down state (e.g. when rebinding shortcuts or pausing hooks).
    pub fn reset_pressed_keys(&mut self) {
        self.pressed_keys.clear();
        self.active_ptt = false;
        self.hands_free_locked = false;
        self.active_command = false;
        self.last_ptt_tap_ms = None;
        self.ptt_tap_count = 0;
    }

    pub fn set_hands_free_locked(&mut self, locked: bool) {
        self.hands_free_locked = locked;
    }

    /// Feed a key-down event at `now_ms`.
    pub fn on_key_down(&mut self, key: &str, now_ms: i64) -> Vec<ShortcutEvent> {
        let newly_pressed = self.pressed_keys.insert(key.to_string());
        if !newly_pressed {
            return Vec::new();
        }

        let mut events = Vec::new();

        if self.matches_subset(ShortcutAction::Dismiss) {
            self.active_ptt = false;
            self.hands_free_locked = false;
            self.active_command = false;
            events.push(ShortcutEvent::CancelActive);
            return events;
        }

        // Longest/most specific chord first (e.g. Ctrl+Win+Space beats Ctrl+Win).
        if self.matches_exact(ShortcutAction::HandsFree) {
            self.active_ptt = false;
            self.hands_free_locked = !self.hands_free_locked;
            events.push(ShortcutEvent::ToggleHandsFree);
            return events;
        }
        if self.matches_exact(ShortcutAction::CommandMode) {
            if !self.active_command {
                self.active_command = true;
                events.push(ShortcutEvent::StartCommandMode);
            }
            return events;
        }
        if self.matches_exact(ShortcutAction::OpenMeetingRecorder) {
            events.push(ShortcutEvent::TriggerNotetaker);
            return events;
        }
        if self.matches_exact(ShortcutAction::PasteLastText) {
            events.push(ShortcutEvent::PasteLastText);
            return events;
        }
        if self.matches_exact(ShortcutAction::CopyLastText) {
            events.push(ShortcutEvent::CopyLastText);
            return events;
        }
        if self.matches_exact(ShortcutAction::Polish) {
            events.push(ShortcutEvent::TriggerPolish);
            return events;
        }
        if self.matches_exact(ShortcutAction::PolishPrompt1) {
            events.push(ShortcutEvent::TriggerCustomPolish);
            return events;
        }
        if self.matches_exact(ShortcutAction::ViewDiff) {
            events.push(ShortcutEvent::ViewDiff);
            return events;
        }
        if self.matches_exact(ShortcutAction::ToggleTranslation) {
            events.push(ShortcutEvent::ToggleTranslation);
            return events;
        }

        if self.matches_exact(ShortcutAction::PushToTalk) {
            let within_window = self
                .last_ptt_tap_ms
                .is_some_and(|prev| now_ms.saturating_sub(prev) <= 500);
            if within_window {
                self.ptt_tap_count = self.ptt_tap_count.saturating_add(1);
            } else {
                self.ptt_tap_count = 1;
            }
            self.last_ptt_tap_ms = Some(now_ms);

            if self.ptt_tap_count == 2 {
                self.active_ptt = false;
                self.hands_free_locked = true;
                events.push(ShortcutEvent::ToggleHandsFree);
            } else if self.ptt_tap_count >= 3 && self.triple_tap_notetaker_enabled {
                self.hands_free_locked = false;
                self.ptt_tap_count = 0;
                events.push(ShortcutEvent::CancelActive);
                events.push(ShortcutEvent::TriggerNotetaker);
            } else if self.hands_free_locked {
                self.hands_free_locked = false;
                events.push(ShortcutEvent::ToggleHandsFree);
            } else if !self.active_ptt {
                self.active_ptt = true;
                events.push(ShortcutEvent::StartPushToTalk);
            }
        }

        events
    }

    /// Feed a key-up event at `now_ms`.
    pub fn on_key_up(&mut self, key: &str, _now_ms: i64) -> Vec<ShortcutEvent> {
        self.pressed_keys.remove(key);
        let mut events = Vec::new();

        if self.active_ptt && !self.matches_subset(ShortcutAction::PushToTalk) {
            self.active_ptt = false;
            if !self.hands_free_locked {
                events.push(ShortcutEvent::StopPushToTalk);
            }
        }

        if self.active_command && !self.matches_subset(ShortcutAction::CommandMode) {
            self.active_command = false;
            events.push(ShortcutEvent::StopCommandMode);
        }

        events
    }

    fn matches_exact(&self, action: ShortcutAction) -> bool {
        self.bindings
            .iter()
            .any(|(a, keys)| *a == action && !keys.is_empty() && *keys == self.pressed_keys)
    }

    fn matches_subset(&self, action: ShortcutAction) -> bool {
        self.bindings
            .iter()
            .any(|(a, keys)| *a == action && !keys.is_empty() && keys.is_subset(&self.pressed_keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::default_shortcuts;

    #[test]
    fn ptt_hold_and_release() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        let ev1 = sm.on_key_down("Control", 1000);
        assert!(ev1.is_empty());
        let ev2 = sm.on_key_down("Super", 1050);
        assert_eq!(ev2, vec![ShortcutEvent::StartPushToTalk]);
        let ev3 = sm.on_key_up("Super", 1800);
        assert_eq!(ev3, vec![ShortcutEvent::StopPushToTalk]);
    }

    #[test]
    fn double_tap_locks_hands_free_and_triple_tap_opens_notetaker() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        assert_eq!(sm.on_key_down("Control", 100), Vec::<ShortcutEvent>::new());
        assert_eq!(
            sm.on_key_down("Super", 110),
            vec![ShortcutEvent::StartPushToTalk]
        );
        sm.on_key_up("Super", 150);
        sm.on_key_up("Control", 160);

        // Second tap within 500ms -> Hands-Free
        sm.on_key_down("Control", 300);
        assert_eq!(
            sm.on_key_down("Super", 310),
            vec![ShortcutEvent::ToggleHandsFree]
        );
        // Releasing keys should NOT stop hands-free
        assert!(sm.on_key_up("Super", 340).is_empty());
        sm.on_key_up("Control", 350);

        // Third tap within 500ms -> Cancel dictation & Trigger Notetaker
        sm.on_key_down("Control", 500);
        assert_eq!(
            sm.on_key_down("Super", 510),
            vec![ShortcutEvent::CancelActive, ShortcutEvent::TriggerNotetaker]
        );
    }

    #[test]
    fn escape_cancels_active_session() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        sm.on_key_down("Control", 100);
        sm.on_key_down("Super", 110);
        let ev = sm.on_key_down("Escape", 200);
        assert_eq!(ev, vec![ShortcutEvent::CancelActive]);
    }

    #[test]
    fn update_bindings_replaces_shortcut_and_clears_stale_keys() {
        let mut entries = default_shortcuts();
        if let Some(ptt) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::PushToTalk)
        {
            ptt.keys = vec!["F8".into()];
            ptt.label = "F8".into();
        }
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        // Simulate a stale stuck modifier before rebinding
        sm.on_key_down("Control", 10);
        sm.update_bindings(&entries, true);

        // New single-key F8 Push-to-Talk should immediately fire
        assert_eq!(
            sm.on_key_down("F8", 200),
            vec![ShortcutEvent::StartPushToTalk]
        );
        assert_eq!(sm.on_key_up("F8", 700), vec![ShortcutEvent::StopPushToTalk]);
    }

    #[test]
    fn rapid_ctrl_win_double_tap_stops_ptt_and_locks_hands_free() {
        let mut sm = ShortcutStateMachine::new(&default_shortcuts(), true);
        sm.on_key_down("Control", 100);
        assert_eq!(
            sm.on_key_down("Super", 120),
            vec![ShortcutEvent::StartPushToTalk]
        );
        assert_eq!(
            sm.on_key_up("Super", 200),
            vec![ShortcutEvent::StopPushToTalk]
        );
        sm.on_key_up("Control", 210);

        sm.on_key_down("Control", 340);
        assert_eq!(
            sm.on_key_down("Super", 360),
            vec![ShortcutEvent::ToggleHandsFree]
        );
    }

    #[test]
    fn toggle_translation_shortcut_fires_when_assigned() {
        let mut entries = default_shortcuts();
        if let Some(t) = entries
            .iter_mut()
            .find(|e| e.action == ShortcutAction::ToggleTranslation)
        {
            t.keys = vec!["Alt".into(), "KeyT".into()];
            t.label = "Alt+T".into();
        }
        let mut sm = ShortcutStateMachine::new(&entries, true);
        assert!(sm.on_key_down("Alt", 100).is_empty());
        assert_eq!(
            sm.on_key_down("KeyT", 120),
            vec![ShortcutEvent::ToggleTranslation]
        );
    }
}
