//! App state with no UI and no I/O: the queue rules, the player's state
//! machine, settings, the sleep timer and the scrobble rules. Everything here
//! is unit-tested without a window or an audio device.

pub mod player;
pub mod queue;
pub mod rng;
pub mod scrobble;
pub mod settings;
pub mod sleep;
pub mod ui;

pub use player::*;
pub use settings::*;
