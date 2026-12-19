// 107T Fleet Link: changed. Was Hardpoint's `fleet-proto` (the whole fleet wire protocol: hello,
// identity keys, invites, roles, unit structure, roll-ups, ship cards and messages). Fleet
// Command uses only the card and the consent rules, so only those are kept.
//! The fleet card and what goes on it: the card's fields and their consent groups ([`card`]),
//! and what a sender agrees to send and a viewer asks to see ([`consent`]). Pure types and
//! logic, shared by the app (which builds and filters cards) and the relay (which passes them
//! on).

pub mod card;
pub mod consent;

pub use card::{CARD_SCHEMA, Card, Consent, FIELDS, FieldDef, FieldValue, Fields, Life, Sharing};
pub use consent::{SendConsent, Subscription, sendable};
