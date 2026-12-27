//! What goes on for as long as the app runs: the page on the screen of the IF68, the
//! lights of the GK64, and message alerts on the GK68. The library in `gk68` does
//! everything that touches a keyboard. Message text is never printed or logged.
mod alert;
mod card;
mod hub;
mod lights;
mod manager;
mod music;
mod page;
mod run;
mod watch;

pub use hub::Apps;
pub use manager::{Live, Report, Wish};
pub use music::available as music_available;
pub use run::{Job, Kind, Status};
