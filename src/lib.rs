//! The podcast director of MoonBase Bridge. The decisions work on a clock in milliseconds that the
//! caller passes in; threads, pipes and HTTP are in the binary.

pub mod config;
pub mod decide;
pub mod director;
pub mod face_model;
pub mod protocol;
pub mod rules;
pub mod signal;
pub mod stage;
pub mod tools;

#[cfg(test)]
mod testing;
