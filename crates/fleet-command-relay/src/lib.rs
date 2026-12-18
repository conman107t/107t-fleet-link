// 107T Fleet Link: new file, not part of the original Hardpoint.
//! The 107T Fleet Command relay. See `docs/fleet-link/DESIGN.md` at the repository root.
//!
//! Players' apps send their status cards here; the fleet board in a browser watches and, for
//! organizers, edits the shared layout. Access comes only from tokens the website signs after it
//! checks the user's Discord roles.

pub mod clock;
pub mod hub;
pub mod protocol;
pub mod server;
pub mod sim;
pub mod store;
pub mod token;
