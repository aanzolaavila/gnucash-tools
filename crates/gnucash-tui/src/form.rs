//! Formulario de captura de una transacción simple (dos splits) en el registro.
use crate::money::{format_date, negate, parse_amount, parse_date, sub};
use crate::pb::{AccountRef, CreateTransactionRequest, Date, SplitInput, account_ref};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Date,
    Num,
    Description,
    Transfer,
    Debit,
    Credit,
}

impl Field {
    pub const ALL: [Field; 6] = [
        Field::Date,
        Field::Num,
        Field::Description,
        Field::Transfer,
        Field::Debit,
        Field::Credit,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Field::Date => "Fecha",
            Field::Num => "Núm.",
            Field::Description => "Descripción",
            Field::Transfer => "Transferencia",
            Field::Debit => "Débito",
            Field::Credit => "Crédito",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TxForm {
    pub values: [String; 6],
    pub focus: usize,
}

impl TxForm {
    pub fn new(today: &Date) -> Self {
        let mut values: [String; 6] = Default::default();
        values[0] = format_date(Some(today));
        Self { values, focus: 0 }
    }

    pub fn get(&self, f: Field) -> &str {
        &self.values[f as usize]
    }

    pub fn set(&mut self, f: Field, v: impl Into<String>) {
        self.values[f as usize] = v.into();
    }

    pub fn focused(&self) -> Field {
        Field::ALL[self.focus]
    }

    pub fn next(&mut self) {
        self.focus = (self.focus + 1) % Field::ALL.len();
    }

    pub fn prev(&mut self) {
        self.focus = (self.focus + Field::ALL.len() - 1) % Field::ALL.len();
    }

    pub fn input(&mut self, c: char) {
        self.values[self.focus].push(c);
    }

    pub fn backspace(&mut self) {
        self.values[self.focus].pop();
    }

    /// Arma la petición: el split de esta cuenta lleva débito − crédito y el
    /// de la transferencia el opuesto.
    pub fn to_request(
        &self,
        account_guid: &str,
        currency: &str,
        transfer: &str,
    ) -> Result<CreateTransactionRequest, String> {
        let post_date = parse_date(self.get(Field::Date))?;
        if transfer.is_empty() {
            return Err("falta la cuenta de transferencia".into());
        }
        let debit = parse_amount(self.get(Field::Debit))?;
        let credit = parse_amount(self.get(Field::Credit))?;
        let value = sub(&debit, &credit);
        if value.num == 0 {
            return Err("el importe no puede ser cero".into());
        }
        let split = |r: account_ref::Ref, v| SplitInput {
            account: Some(AccountRef { r#ref: Some(r) }),
            value: Some(v),
            ..Default::default()
        };
        Ok(CreateTransactionRequest {
            post_date: Some(post_date),
            currency: currency.to_string(),
            num: self.get(Field::Num).trim().to_string(),
            description: self.get(Field::Description).trim().to_string(),
            splits: vec![
                split(account_ref::Ref::Guid(account_guid.to_string()), value),
                split(account_ref::Ref::Guid(transfer.to_string()), negate(&value)),
            ],
            ..Default::default()
        })
    }
}
