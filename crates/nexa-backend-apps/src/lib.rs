//! User-scoped application backends: Flatpak, Snap and AppImage.
//!
//! These are deliberately separate from the distribution adapters in `nexa-backend-native`. A
//! Flatpak application and an `apt` package are different kinds of thing: one is a sandboxed
//! application in the user's installation, the other is a file the system package manager owns.
//! Nexa reports them separately and never claims to own what it does not.
//!
//! All three are optional. Absent `flatpak` or `snap` is reported as "unavailable", and AppImage
//! needs no system tool at all because Nexa is its manager.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

pub mod appimage;
mod flatpak;
mod run;
mod snap;

pub use appimage::{Layout, Registration, Store, desktop_entry, digest_of, hash_matches};
pub use flatpak::FlatpakBackend;
pub use run::Tool;
pub use snap::SnapBackend;
