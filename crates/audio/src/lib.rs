//! Sonora's native audio engine: decode, DSP, mixing and output.
//! See `engine.rs` for how the pieces fit.

pub mod automix;
pub mod dsp;
pub mod engine;
pub mod source;

pub use engine::{DecodedInfo, Dsp, Engine, Event, Snapshot, TrackSpec, Transition, decode_probe, output_devices};
pub use source::Media;
