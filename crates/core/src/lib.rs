//! Platform-independent core of Black Box: measuring, storage and diagnosis.
#![forbid(unsafe_code)]

pub mod baseline;
pub mod diagnosis;
pub mod engine;
pub mod incident;
pub mod model;
pub mod schedule;
pub mod sim;
pub mod stats;
pub mod store;
pub mod window;
