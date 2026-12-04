//! Signaux, procédures et paramètres d'appel : le port de `libobs/callback/`.
//!
//! - [`decl`] : déclarations façon prototype C (`"void volume(ptr source, in out float volume)"`),
//!   acceptées et refusées exactement comme libobs ;
//! - [`calldata`] : paramètres nommés et typés ;
//! - [`signal`] : émission vers des abonnés, sans verrou tenu pendant les rappels ;
//! - [`proc`] : fonctions appelables par leur nom.

pub mod calldata;
pub mod decl;
pub mod proc;
pub mod signal;

pub use calldata::{CallValue, Calldata, Object};
pub use decl::{DeclError, DeclInfo, DeclParam, PARAM_IN, PARAM_OUT, ParamType, parse_decl};
pub use proc::ProcHandler;
pub use signal::{AddError, ConnectionId, SignalHandler, remove_current};
