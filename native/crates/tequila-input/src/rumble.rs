//! The motors of the pads.
//!
//! Telling a pad to turn its motors can take milliseconds, so the game leaves what it wants here and a thread of its own tells the newest.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::feedback::{Feedback, Motors};
use crate::joined::{MotorTarget, motor_updates};
use crate::pad::PADS;
use crate::pad_camera::PadConnection;
use crate::{pads, playstation, sdl, xbox_led};

/// What the pads were told, or are to be told.
#[derive(Clone, Debug, Default, PartialEq)]
struct Wanted {
    motors: Motors,
    /// The pads whose motors turn; the others' rest.
    targets: Vec<MotorTarget>,
    connections: [Option<PadConnection>; PADS],
    /// Opaque identity of the engine pad that last requested a grip effect.
    owner: Option<usize>,
    routed: bool,
    /// The strength the player set, by its changes.
    feedback: Feedback,
    /// The program ends: whatever a frame still asks for, no motor turns again.
    over: bool,
}

static WANTED: Mutex<Wanted> = Mutex::new(Wanted {
    motors: Motors::NONE, targets: Vec::new(), connections: [None; PADS],
    owner: None, routed: false, feedback: Feedback::FIRST, over: false,
});
static CHANGED: Condvar = Condvar::new();

// Separate quotas stop frequent game effects from crowding out route changes.
static ROUTES: AtomicU32 = AtomicU32::new(32);
static GRIPS: AtomicU32 = AtomicU32::new(96);

pub(super) fn take_log(budget: &AtomicU32) -> bool {
    budget.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)).is_ok()
}

fn wanted() -> MutexGuard<'static, Wanted> {
    WANTED.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) fn set(low: f32, high: f32) {
    set_for(0, low, high);
}

/// Only a pad owning a live effect may stop it. The game also ticks
/// unassigned pad objects. Their idle frames must not cancel the active pad.
pub(crate) fn set_for(owner: usize, low: f32, high: f32) {
    let speed = |level: f32| (level.clamp(0.0, 1.0) * f32::from(u16::MAX)) as u16;
    let mut wanted = wanted();
    if wanted.over || (wanted.routed && wanted.targets.is_empty()) {
        return;
    }
    let motors = Feedback::current().motors(speed(low), speed(high));
    if motors.speeds() == (0, 0) {
        release_owned(&mut wanted, owner, "game-stop");
    } else if wanted.motors != motors || wanted.owner != Some(owner) {
        if wanted.owner != Some(owner) && take_log(&GRIPS) {
            let (low, high) = motors.speeds();
            tracing::info!(low, high, "HF5 grip: game-start");
        }
        wanted.owner = Some(owner);
        wanted.motors = motors;
        CHANGED.notify_one();
    }
}

fn release_owned(wanted: &mut Wanted, owner: usize, reason: &'static str) {
    if wanted.owner == Some(owner) {
        wanted.motors = Motors::NONE;
        wanted.owner = None;
        if take_log(&GRIPS) {
            tracing::info!(reason, "HF5 grip: stop");
        }
        CHANGED.notify_one();
    }
}

pub(crate) fn release(owner: usize, reason: &'static str) {
    release_owned(&mut wanted(), owner, reason);
}

fn retire(wanted: &mut Wanted) {
    Motors::invalidate_route();
    wanted.motors = Motors::NONE;
    wanted.owner = None;
    CHANGED.notify_one();
}

/// WGI can detect a replacement while the same host slot stays populated.
pub(super) fn xbox_lost(reason: &'static str) {
    let mut wanted = wanted();
    if wanted.targets.contains(&MotorTarget::Host(0)) {
        let held = wanted.owner.is_some();
        retire(&mut wanted);
        if take_log(&ROUTES) {
            tracing::info!(reason, held, "HF5 grip: Xbox route retired");
        }
    }
}

#[cfg(test)]
pub(crate) fn route(targets: &[MotorTarget]) {
    route_connected(targets, &[PadConnection::XInput; PADS], true);
}

/// Retire the request synchronously even if the worker has not seen the
/// preceding disconnect. A later reconnect requires a fresh game command.
pub(crate) fn route_connected(targets: &[MotorTarget], ids: &[PadConnection; PADS], focused: bool) {
    let mut connections = [None; PADS];
    for &target in targets {
        if let MotorTarget::Host(place) = target {
            connections[place] = Some(ids[place]);
        }
    }
    let mut wanted = wanted();
    if !wanted.over && (!wanted.routed || wanted.targets != targets || wanted.connections != connections) {
        let held = wanted.owner.is_some();
        let previous = wanted.targets.len();
        let replaced = wanted.targets == targets && wanted.connections != connections;
        retire(&mut wanted);
        wanted.routed = true;
        wanted.connections = connections;
        wanted.targets.clear();
        wanted.targets.extend_from_slice(targets);
        if take_log(&ROUTES) {
            tracing::info!(focused, previous, current = targets.len(), replaced, held, "HF5 grip: route changed");
        }
    }
}

/// The player set another strength.
pub(crate) fn strength_changed(feedback: Feedback) {
    let mut wanted = wanted();
    wanted.feedback = feedback;
    if !feedback.enabled() {
        wanted.owner = None;
        wanted.motors = Motors::NONE;
    }
    CHANGED.notify_one();
}

fn tell(target: MotorTarget, motors: Motors) {
    match target {
        MotorTarget::Host(place) => pads::rumble(place, motors),
        MotorTarget::Hid(id) => playstation::rumble(id, motors),
    }
}

/// Begins telling the pads.
pub(crate) fn start() {
    let telling = std::thread::Builder::new().name("input: rumble".into()).spawn(|| {
        let mut told = Wanted::default();
        let mut accent = xbox_led::Accent::default();
        loop {
            let moving = accent.tick(told.motors);
            let next = {
                let mut wanted = wanted();
                while *wanted == told {
                    if moving {
                        wanted = CHANGED.wait_timeout(wanted, xbox_led::PERIOD).unwrap_or_else(PoisonError::into_inner).0;
                        break;
                    }
                    wanted = CHANGED.wait(wanted).unwrap_or_else(PoisonError::into_inner);
                }
                wanted.clone()
            };
            if next == told {
                continue;
            }
            motor_updates(&told.targets, &next.targets, next.motors, tell);
            told = next;
        }
    });
    if let Err(why) = telling {
        tracing::warn!(%why, "pads: no rumble");
    }
}

/// Every motor off, before this returns, and for good.
pub(crate) fn stop() {
    let targets = {
        let mut wanted = wanted();
        wanted.over = true;
        retire(&mut wanted);
        // The thread may be telling them the last levels just now; it says this after that.
        CHANGED.notify_one();
        std::mem::take(&mut wanted.targets)
    };
    for target in targets {
        tell(target, Motors::NONE);
    }
    sdl::told();
}

/// What the motors are to do now: the low one, and the high one.
#[cfg(test)]
pub(crate) fn wanted_speeds() -> (u16, u16) {
    wanted().motors.speeds()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hf5_no_replay_after_focus_loss_or_same_slot_replacement() {
        if !crate::alone(concat!(module_path!(), "::hf5_no_replay_after_focus_loss_or_same_slot_replacement"), &[]) {
            return;
        }
        let xbox = [MotorTarget::Host(0)];
        let mut ids = [PadConnection::XInput; PADS];
        ids[0] = PadConnection::Sdl { id: 8, steam: false };
        route_connected(&xbox, &ids, true);
        set_for(1, 0.5, 1.0);
        let queued = wanted().motors;
        for _ in 0..500 {
            route_connected(&xbox, &ids, true);
            assert_eq!(queued.speeds(), (32767, 65535));
        }
        // Lose and regain focus before a worker can observe either transition.
        route_connected(&[], &ids, false);
        set_for(1, 1.0, 1.0);
        route_connected(&xbox, &ids, true);
        assert_eq!(wanted_speeds(), (0, 0));
        assert_eq!(queued.speeds(), (0, 0));
        set_for(1, 0.5, 1.0);
        let replacing = wanted().motors;
        ids[0] = PadConnection::Sdl { id: 9, steam: false };
        route_connected(&xbox, &ids, true);
        assert_eq!(wanted_speeds(), (0, 0));
        assert_eq!(replacing.speeds(), (0, 0));
        set_for(1, 0.5, 1.0);
        let cached = wanted().motors;
        xbox_lost("detached");
        assert_eq!(cached.speeds(), (0, 0));
        assert_eq!(wanted_speeds(), (0, 0));
        set_for(1, 0.5, 1.0);
        assert_eq!(wanted_speeds(), (32767, 65535));
    }

    #[test]
    fn hf5_inactive_slots_cannot_stop_a_live_grip() {
        if !crate::alone(concat!(module_path!(), "::hf5_inactive_slots_cannot_stop_a_live_grip"), &[]) {
            return;
        }
        route(&[MotorTarget::Host(0)]);
        set_for(1, 1.0, 1.0);
        set_for(2, 0.0, 0.0);
        release(2, "inactive");
        assert_eq!(wanted_speeds(), (65535, 65535));
        release(1, "disconnected");
        assert_eq!(wanted_speeds(), (0, 0));
    }

    #[test]
    fn hf5_diagnostic_limit_never_wraps() {
        let budget = AtomicU32::new(2);
        assert!(take_log(&budget));
        assert!(take_log(&budget));
        assert!(!take_log(&budget));
        assert!(!take_log(&budget));
    }

    #[test]
    fn after_the_end_no_frame_turns_a_motor_again() {
        if !crate::alone(concat!(module_path!(), "::after_the_end_no_frame_turns_a_motor_again"), &[]) {
            return;
        }
        let pad = [MotorTarget::Host(0)];
        route(&pad);
        set(1.0, 0.5);
        assert_eq!((wanted_speeds(), &wanted().targets[..]), ((0xFFFF, 0x7FFF), &pad[..]));
        for _ in 0..2 {
            stop();
            route(&pad);
            set(1.0, 0.5);
            assert_eq!((wanted_speeds(), wanted().targets.len()), ((0, 0), 0));
        }
    }
}
