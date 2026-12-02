//! Settings models (W1148): the rows every page is built from, and the PIN gate. Pure (R5): the GTK view draws
//! them and sends keys in. The rail/detail shell and the pages arrive in W1148's second half and W1150+.

pub mod page;
pub mod pin;
pub mod row;

pub use page::{page_for, Page, Reason};
pub use pin::{PinGate, Stored};
pub use row::{Row, RowEvent, RowKind};
