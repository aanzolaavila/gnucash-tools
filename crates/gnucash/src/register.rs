//! Registro de una cuenta, como la vista "account register" de GnuCash:
//! splits en orden, con saldo corrido y la cuenta de contrapartida.
use crate::account::Account;
use crate::error::{Error, Result};
use crate::transaction::{Split, Transaction};
use crate::types::{Date, Numeric};

/// Una fila del registro.
#[derive(Debug, Clone, Copy)]
pub struct RegisterEntry<'b> {
    pub split: Split<'b>,
    pub transaction: Transaction<'b>,
    /// Saldo de la cuenta después de este split.
    pub balance: Numeric,
    /// Número de splits de la transacción (más de 2 = "split transaction").
    pub split_count: usize,
    /// Cuenta del otro split si la transacción tiene exactamente dos.
    pub transfer: Option<Account<'b>>,
}

/// Registro de una cuenta en un rango de fechas (ambos extremos incluidos).
#[derive(Debug, Clone)]
pub struct Register<'b> {
    pub account: Account<'b>,
    /// Saldo antes del primer día del rango.
    pub opening_balance: Numeric,
    pub entries: Vec<RegisterEntry<'b>>,
    /// Saldo al final del rango.
    pub closing_balance: Numeric,
}

impl<'b> Account<'b> {
    /// Registro de la cuenta (solo sus splits propios) entre `from` y `to`.
    pub fn register(self, from: Option<Date>, to: Option<Date>) -> Result<Register<'b>> {
        if let (Some(f), Some(t)) = (from, to) {
            if f > t {
                return Err(Error::invalid(format!(
                    "from_date {f} is after to_date {t}"
                )));
            }
        }
        let zero = Numeric::new(0, 1).expect("0/1");
        let mut opening = zero;
        let mut entries = Vec::new();
        for split in self.splits() {
            let transaction = split.transaction();
            let date = transaction.post_date();
            if from.is_some_and(|f| date.is_some_and(|d| d < f)) {
                opening = split.running_balance();
                continue;
            }
            if to.is_some_and(|t| date.is_some_and(|d| d > t)) {
                break; // la lista está ordenada por fecha
            }
            entries.push(RegisterEntry {
                split,
                transaction,
                balance: split.running_balance(),
                split_count: transaction.splits().len(),
                transfer: split.other_split().and_then(|o| o.account()),
            });
        }
        let closing_balance = entries.last().map_or(opening, |e| e.balance);
        Ok(Register {
            account: self,
            opening_balance: opening,
            entries,
            closing_balance,
        })
    }
}
