//! Deterministic editing primitives shared by Frameweft's editor and render jobs.
//! No OS, decoder, file or network access. Input and output ranges are [start, end).
#![forbid(unsafe_code)]
pub mod clock;
pub mod frames;
pub mod geometry;
pub mod migration;
pub mod objects;
pub mod ranges;
pub mod retime;
