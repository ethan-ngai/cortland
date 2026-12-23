//! Leaves the 18 MB KEMAR response set out of every binary.
//!
//! Cortland renders binaural audio with the default KU100 set. OpenJOC checks an
//! asset's length and digest before use, so selecting KEMAR returns an error.

pub const ASSET: &[u8] = &[];
