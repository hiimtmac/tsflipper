//! Everything between the Slint view and tailscaled: the Unix-socket transport
//! for the generated LocalAPI client, error classification, the settings the app
//! toggles, and the controller.

pub mod backend;
pub mod controller;
pub mod failure;
pub mod localapi;
pub mod settings;
pub mod setup;
pub mod transport;
pub mod view;

pub use backend::BackendState;
pub use controller::{Action, Config, Controller, Phase, SetupPhase, SetupState, ViewState};
pub use failure::{Failure, FailureKind};
pub use settings::{Setting, Values};
/// The generated client, re-exported so callers use the same version.
pub use tailscale_localapi as api;
