//! Wrapper seguro sobre el motor de GnuCash (`libgnucash` 5.14).
//!
//! Todo el `unsafe` escrito a mano del proyecto vive en este crate. Las
//! invariantes del motor se expresan como tipos (ver ADR 0002):
//!
//! - El motor corre en un único hilo ([`Engine`]); sus objetos son `!Send`.
//! - Los handles ([`Account`], [`Transaction`]…) llevan el lifetime del
//!   préstamo del libro y no pueden escapar de [`EngineCtx::read`]/[`EngineCtx::write`].
//! - Solo `Book<Writable>` tiene operaciones de escritura.
//! - Solo una `TxBuilder<Balanced>` se puede confirmar.
//! - Borrar pide `&mut Book`: no puede quedar otro handle vivo.
//!
//! Estas propiedades se comprueban al compilar. Los ejemplos `compile_fail`
//! siguientes documentan, y verifican con `cargo test --doc`, lo que el
//! compilador rechaza. El código de error esperado se valida en nightly; cada
//! caso se revisó a mano para confirmar que falla por la razón indicada.
//!
//! Un handle no puede sobrevivir al closure de lectura (error de lifetime):
//! ```compile_fail
//! # use gnucash::*;
//! fn leak(ctx: &mut EngineCtx) -> Result<Account<'static>> {
//!     ctx.read(|book| Ok(book.root_account()))
//! }
//! ```
//!
//! Ni salir del hilo del motor como resultado de `Engine::run`:
//! ```compile_fail,E0277
//! # use gnucash::*;
//! fn leak(engine: &Engine) {
//!     let _ = engine.run(|ctx| ctx.read(|book| Ok(book.root_account())));
//! }
//! ```
//!
//! Un handle no puede cruzar a otro hilo:
//! ```compile_fail,E0277
//! # use gnucash::*;
//! fn send(book: &Book<'_, ReadOnly>) {
//!     let acc = book.root_account();
//!     std::thread::spawn(move || acc.name());
//! }
//! ```
//!
//! Un libro de solo lectura no tiene operaciones de escritura:
//! ```compile_fail,E0599
//! # use gnucash::*;
//! fn write(book: &Book<'_, ReadOnly>, tx: TxBuilder<'_, Balanced>) {
//!     let _ = book.commit_transaction(tx);
//! }
//! ```
//!
//! Una transacción sin verificar que cuadra no se puede confirmar:
//! ```compile_fail,E0308
//! # use gnucash::*;
//! fn commit<'b>(book: &'b Book<'_, Writable>, tx: TxBuilder<'b, Unbalanced>) {
//!     let _ = book.commit_transaction(tx);
//! }
//! ```
//!
//! No se puede borrar mientras haya otro handle vivo:
//! ```compile_fail,E0502
//! # use gnucash::*;
//! fn delete(book: &mut Book<'_, Writable>, g: Guid) {
//!     let t = book.transaction(g).unwrap();
//!     book.delete_transaction(g).unwrap();
//!     let _ = t.description();
//! }
//! ```

mod account;
mod backup;
mod book;
mod budget;
mod business;
mod commodity;
mod engine;
mod error;
mod events;
mod ffi;
mod lot;
mod price;
mod register;
mod schedule;
mod session;
mod transaction;
mod types;

pub use account::{Account, NewAccount, PostableAccount};
pub use book::{AccountRef, Book, Mode, ReadOnly, Writable};
pub use budget::{Budget, NewBudget};
pub use business::{
    Customer, Entry, Invoice, NewEntry, NewInvoice, NewParty, NewPayment, Owner, Payment,
    PostInvoice, Vendor,
};
pub use commodity::{Commodity, Currency, Money};
pub use engine::{Engine, EngineConfig, EngineCtx};
pub use error::{BackendErrorKind, Error, Result};
pub use events::{EngineEvent, EventKind};
pub use lot::Lot;
pub use price::{NewPrice, PriceInfo, PriceType};
pub use register::{Register, RegisterEntry};
pub use schedule::{
    NewScheduledTransaction, PeriodType, Recurrence, ScheduledTransaction, TemplateSplit,
    TemplateSplitInfo, WeekendAdjust,
};
pub use session::SessionMode;
pub use transaction::{
    Balanced, Committed, MAX_IDEMPOTENCY_KEY_LEN, ReconcileState, Split, SplitInput, Transaction,
    TxBuilder, Unbalanced,
};
pub use types::{AccountType, Date, Guid, Numeric};
