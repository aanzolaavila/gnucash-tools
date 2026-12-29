//! Entradas y salidas de las tools, con su conversión desde y hacia el
//! contrato. Los comentarios `///` de los campos son las descripciones que
//! recibe el modelo en el JSON Schema.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::format::{AccountName, Amount, Commodity, Day, IdempotencyKey, Short};
use crate::pb;

/// Movimientos que devuelve `get_account_register` si no se pide otro límite.
pub const DEFAULT_REGISTER_LIMIT: u32 = 200;
/// Espera máxima de `watch_events`.
pub const MAX_WAIT_SECONDS: u32 = 30;

/// Declara la entrada de una tool. Un campo desconocido es un error: si el
/// modelo escribe mal un nombre, debe enterarse.
macro_rules! input {
    ($(#[$meta:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        #[derive(Debug, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $name { $($body)* }
    };
}

/// Declara una salida.
macro_rules! output {
    ($(#[$meta:meta])* $name:ident { $($body:tt)* }) => {
        $(#[$meta])*
        #[derive(Debug, Serialize, JsonSchema)]
        pub struct $name { $($body)* }
    };
}

fn wrap<A, B: From<A>>(v: Option<A>) -> Option<B> {
    v.map(Into::into)
}

fn list<A, B: From<A>>(v: Vec<A>) -> Vec<B> {
    v.into_iter().map(Into::into).collect()
}

// ---------------------------------------------------------------- entradas

input!(Empty {});

input!(ListAccountsIn {
    /// Incluye las cuentas ocultas.
    #[serde(default)]
    pub include_hidden: bool,
});

input!(AccountIn {
    pub account: AccountName,
});

input!(GuidIn {
    /// GUID del objeto (32 dígitos hexadecimales).
    pub guid: String,
});

fn default_limit() -> u32 {
    DEFAULT_REGISTER_LIMIT
}

input!(RegisterIn {
    pub account: AccountName,
    /// Primer día, incluido (YYYY-MM-DD). Si se omite, desde el principio.
    pub from_date: Option<Day>,
    /// Último día, incluido (YYYY-MM-DD). Si se omite, hasta el final.
    pub to_date: Option<Day>,
    /// Máximo de movimientos. Si hay más, se devuelven los más recientes y
    /// `truncated` es true.
    #[serde(default = "default_limit")]
    #[schemars(range(min = 1))]
    pub limit: u32,
});

input!(BalanceIn {
    pub account: AccountName,
    /// Saldo al final de ese día (YYYY-MM-DD). Si se omite, todo el libro.
    pub as_of: Option<Day>,
    /// Suma también las subcuentas.
    #[serde(default)]
    pub include_subaccounts: bool,
});

input!(CreateAccountIn {
    /// Nombre corto, sin el del padre. No puede repetirse entre hermanas.
    pub name: String,
    /// `root` y `currency` existen en el contrato, pero no se pueden crear.
    #[serde(rename = "type")]
    pub kind: Short<pb::AccountType>,
    pub commodity: Commodity,
    /// Cuenta padre: GUID o nombre completo. Si se omite, es de primer nivel.
    pub parent: Option<AccountName>,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub description: String,
    /// Cuenta agrupadora: no admite movimientos.
    #[serde(default)]
    pub placeholder: bool,
});

input!(SplitIn {
    pub account: AccountName,
    /// Valor en la moneda de la transacción: positivo = débito, negativo =
    /// crédito. Los `value` de todos los splits deben sumar 0.
    pub value: Amount,
    /// Cantidad en el commodity de la cuenta. Obligatoria solo si ese commodity
    /// no es la moneda de la transacción (p. ej. número de acciones).
    pub amount: Option<Amount>,
    #[serde(default)]
    pub memo: String,
    #[serde(default)]
    pub action: String,
});

input!(CreateTransactionIn {
    /// Fecha de la transacción (YYYY-MM-DD).
    pub post_date: Day,
    /// Moneda de la transacción, ISO 4217 (p. ej. "USD").
    pub currency: String,
    /// Número o referencia, p. ej. el de un cheque.
    #[serde(default)]
    pub num: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub notes: String,
    /// Al menos dos.
    #[schemars(length(min = 2))]
    pub splits: Vec<SplitIn>,
    pub idempotency_key: IdempotencyKey,
});

input!(BatchIn {
    /// Se crean todas o ninguna. Cada una lleva su propia `idempotency_key`.
    #[schemars(length(min = 1))]
    pub transactions: Vec<CreateTransactionIn>,
});

input!(ReconcileIn {
    /// GUID del split (no de la transacción).
    pub split_guid: String,
    /// "n" = sin conciliar, "c" = compensado, "y" = conciliado, "f" = congelado.
    #[schemars(extend("enum" = ["n", "c", "y", "f"]))]
    pub reconcile_state: String,
    /// Solo con "y": fecha de conciliación (YYYY-MM-DD). Si se omite, ahora.
    pub date_reconciled: Option<Day>,
    /// Obligatorio (true) para quitarle el estado "y" a un split. Confírmalo
    /// antes con el usuario.
    #[serde(default)]
    pub confirm_unreconcile: bool,
});

input!(AddPriceIn {
    pub commodity: Commodity,
    /// Moneda del precio, ISO 4217.
    pub currency: String,
    /// Día del precio (YYYY-MM-DD).
    pub date: Day,
    /// Precio de una unidad del commodity en `currency`.
    pub value: Amount,
    /// "last" (por defecto), "bid", "ask", "nav" o "transaction".
    #[serde(default, rename = "type")]
    pub kind: String,
    /// Reemplaza el precio que ya haya ese día para el mismo par. Si es false y
    /// existe uno, da ALREADY_EXISTS. Confírmalo antes con el usuario.
    #[serde(default)]
    pub replace_existing: bool,
});

input!(CreateLotIn {
    pub account: AccountName,
    #[serde(default)]
    pub title: String,
});

input!(AddSplitToLotIn {
    pub lot_guid: String,
    /// Split de la misma cuenta que el lote.
    pub split_guid: String,
});

input!(WatchIn {
    /// Cursor de la llamada anterior. Si se omite, empieza a escuchar ahora.
    pub cursor: Option<String>,
    /// Tipos de entidad a devolver ("Trans", "Account", "Split", "Price",
    /// "Commodity"…). Vacío = todos.
    #[serde(default)]
    pub entity_types: Vec<String>,
    /// Segundos que espera si aún no hay eventos después de `cursor`.
    #[serde(default)]
    #[schemars(range(max = 30))]
    pub wait_seconds: u32,
});

input!(RecurrenceIn {
    pub period: Short<pb::PeriodType>,
    /// Cada cuántos periodos ocurre.
    #[serde(default = "one")]
    #[schemars(range(min = 1))]
    pub multiplier: i32,
    /// Primer día; fija la fase (día del mes, día de la semana…).
    pub start: Day,
    /// Si cae en fin de semana: "none" no la mueve, "back" la pasa al día hábil
    /// anterior y "forward" al siguiente.
    #[serde(default = "no_adjust")]
    pub weekend_adjust: Short<pb::WeekendAdjust>,
});

fn one() -> i32 {
    1
}

fn no_adjust() -> Short<pb::WeekendAdjust> {
    Short::new(pb::WeekendAdjust::None as i32)
}

input!(TemplateSplitIn {
    pub account: AccountName,
    /// Positivo = débito, negativo = crédito, en la moneda de la plantilla. La
    /// suma de todos debe ser 0.
    pub amount: Amount,
});

input!(CreateScheduledIn {
    /// No puede repetirse.
    pub name: String,
    pub recurrence: RecurrenceIn,
    /// Si se omite, la de `recurrence.start`.
    pub start_date: Option<Day>,
    /// Último día posible. Excluye `occurrences`.
    pub end_date: Option<Day>,
    /// Número de veces; 0 = sin límite, máximo 1000. Excluye `end_date`.
    #[serde(default)]
    #[schemars(range(min = 0, max = 1000))]
    pub occurrences: i32,
    #[serde(default)]
    pub disabled: bool,
    /// GnuCash la crea sin preguntar. Exige que todas las cuentas estén en
    /// `currency`.
    #[serde(default)]
    pub auto_create: bool,
    /// Moneda de la plantilla, ISO 4217.
    pub currency: String,
    /// Descripción de las transacciones que se creen.
    #[serde(default)]
    pub description: String,
    /// Al menos dos.
    #[schemars(length(min = 2))]
    pub splits: Vec<TemplateSplitIn>,
});

input!(NextOccurrencesIn {
    /// GUID de la transacción programada.
    pub guid: String,
    /// Cuántas fechas devolver.
    #[serde(default = "ten")]
    #[schemars(range(min = 1, max = 1000))]
    pub count: i32,
});

fn ten() -> i32 {
    10
}

input!(CreateBudgetIn {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[schemars(range(min = 1, max = 60))]
    pub num_periods: i32,
    /// Duración y fase de los periodos.
    pub recurrence: RecurrenceIn,
});

input!(GetBudgetAmountIn {
    pub budget_guid: String,
    pub account: AccountName,
    /// Número de periodo, desde 0.
    #[schemars(range(min = 0))]
    pub period: i32,
});

input!(SetBudgetAmountIn {
    pub budget_guid: String,
    pub account: AccountName,
    /// Número de periodo, desde 0.
    #[schemars(range(min = 0))]
    pub period: i32,
    /// Monto presupuestado. Si se omite, se BORRA el monto que hubiera.
    pub amount: Option<Amount>,
});

input!(CreatePartyIn {
    /// Número visible. Si se omite, el siguiente del libro.
    #[serde(default)]
    pub id: String,
    pub name: String,
    /// ISO 4217.
    pub currency: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub email: String,
});

input!(ListPartiesIn {
    #[serde(default)]
    pub include_inactive: bool,
});

input!(CreateInvoiceIn {
    /// Número visible. Si se omite, el siguiente del libro.
    #[serde(default)]
    pub id: String,
    /// GUID de un cliente (factura de venta) o de un proveedor (de compra).
    pub owner_guid: String,
    /// Si se omite, la del dueño; si no, debe coincidir con ella.
    #[serde(default)]
    pub currency: String,
    /// Fecha de apertura (YYYY-MM-DD).
    pub date_opened: Day,
    #[serde(default)]
    pub notes: String,
});

input!(AddInvoiceEntryIn {
    pub invoice_guid: String,
    /// Si se omite, la fecha de apertura de la factura.
    pub date: Option<Day>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub action: String,
    /// Mayor que 0.
    pub quantity: Amount,
    /// Precio unitario, 0 o más, en la moneda de la factura.
    pub price: Amount,
    /// Cuenta en la moneda de la factura. Normalmente de ingreso (cliente) o de
    /// gasto (proveedor); también activo, pasivo o tarjeta de crédito.
    pub account: AccountName,
});

input!(PostInvoiceIn {
    pub invoice_guid: String,
    /// Cuenta `receivable` (cliente) o `payable` (proveedor) en la moneda de la
    /// factura.
    pub account: AccountName,
    /// Fecha de publicación (YYYY-MM-DD).
    pub post_date: Day,
    /// Vencimiento. Si se omite, igual a `post_date`.
    pub due_date: Option<Day>,
    #[serde(default)]
    pub memo: String,
    /// Junta en un solo split las líneas de una misma cuenta.
    #[serde(default)]
    pub accumulate_splits: bool,
});

input!(ListInvoicesIn {
    /// GUID de un cliente o proveedor. Si se omite, todas las facturas.
    #[serde(default)]
    pub owner_guid: String,
});

input!(ApplyPaymentIn {
    /// GUID del cliente o proveedor.
    pub owner_guid: String,
    /// Cuenta `receivable` o `payable` donde se publicaron las facturas.
    pub posted_account: AccountName,
    /// Banco o caja por donde entra o sale el dinero.
    pub transfer_account: AccountName,
    /// Mayor que 0, en la moneda del dueño.
    pub amount: Amount,
    /// Fecha del pago (YYYY-MM-DD).
    pub date: Day,
    #[serde(default)]
    pub memo: String,
    /// Número o referencia, p. ej. el de un cheque.
    #[serde(default)]
    pub num: String,
});

// ---------------------------------------------------------------- entrada -> contrato

impl From<ListAccountsIn> for pb::ListAccountsRequest {
    fn from(v: ListAccountsIn) -> Self {
        Self {
            include_hidden: v.include_hidden,
        }
    }
}

impl From<AccountIn> for pb::GetAccountRequest {
    fn from(v: AccountIn) -> Self {
        Self {
            account: Some(v.account.into()),
        }
    }
}

impl From<BalanceIn> for pb::GetBalanceRequest {
    fn from(v: BalanceIn) -> Self {
        Self {
            account: Some(v.account.into()),
            as_of: wrap(v.as_of),
            include_subaccounts: v.include_subaccounts,
        }
    }
}

impl From<CreateAccountIn> for pb::CreateAccountRequest {
    fn from(v: CreateAccountIn) -> Self {
        Self {
            name: v.name,
            r#type: v.kind.value(),
            commodity: Some(v.commodity.into()),
            parent: wrap(v.parent),
            code: v.code,
            description: v.description,
            placeholder: v.placeholder,
        }
    }
}

impl From<SplitIn> for pb::SplitInput {
    fn from(v: SplitIn) -> Self {
        Self {
            account: Some(v.account.into()),
            value: Some(v.value.into()),
            amount: wrap(v.amount),
            memo: v.memo,
            action: v.action,
        }
    }
}

impl From<CreateTransactionIn> for pb::CreateTransactionRequest {
    fn from(v: CreateTransactionIn) -> Self {
        Self {
            post_date: Some(v.post_date.into()),
            currency: v.currency,
            num: v.num,
            description: v.description,
            notes: v.notes,
            splits: list(v.splits),
            idempotency_key: v.idempotency_key.into(),
        }
    }
}

impl From<BatchIn> for pb::BatchCreateTransactionsRequest {
    fn from(v: BatchIn) -> Self {
        Self {
            transactions: list(v.transactions),
        }
    }
}

impl From<ReconcileIn> for pb::SetReconcileStateRequest {
    fn from(v: ReconcileIn) -> Self {
        Self {
            split_guid: v.split_guid,
            reconcile_state: v.reconcile_state,
            date_reconciled: wrap(v.date_reconciled),
            confirm_unreconcile: v.confirm_unreconcile,
        }
    }
}

impl From<AddPriceIn> for pb::AddPriceRequest {
    fn from(v: AddPriceIn) -> Self {
        Self {
            commodity: Some(v.commodity.into()),
            currency: v.currency,
            date: Some(v.date.into()),
            value: Some(v.value.into()),
            r#type: v.kind,
            replace_existing: v.replace_existing,
        }
    }
}

impl From<AccountIn> for pb::ListLotsRequest {
    fn from(v: AccountIn) -> Self {
        Self {
            account: Some(v.account.into()),
        }
    }
}

impl From<CreateLotIn> for pb::CreateLotRequest {
    fn from(v: CreateLotIn) -> Self {
        Self {
            account: Some(v.account.into()),
            title: v.title,
        }
    }
}

impl From<AddSplitToLotIn> for pb::AddSplitToLotRequest {
    fn from(v: AddSplitToLotIn) -> Self {
        Self {
            lot_guid: v.lot_guid,
            split_guid: v.split_guid,
        }
    }
}

impl From<RecurrenceIn> for pb::Recurrence {
    fn from(v: RecurrenceIn) -> Self {
        Self {
            period: v.period.value(),
            multiplier: v.multiplier,
            start: Some(v.start.into()),
            weekend_adjust: v.weekend_adjust.value(),
        }
    }
}

impl From<TemplateSplitIn> for pb::TemplateSplit {
    fn from(v: TemplateSplitIn) -> Self {
        Self {
            account: Some(v.account.into()),
            amount: Some(v.amount.into()),
        }
    }
}

impl From<CreateScheduledIn> for pb::CreateScheduledTransactionRequest {
    fn from(v: CreateScheduledIn) -> Self {
        Self {
            name: v.name,
            recurrence: Some(v.recurrence.into()),
            start_date: wrap(v.start_date),
            end_date: wrap(v.end_date),
            occurrences: v.occurrences,
            disabled: v.disabled,
            auto_create: v.auto_create,
            currency: v.currency,
            description: v.description,
            splits: list(v.splits),
        }
    }
}

impl From<NextOccurrencesIn> for pb::GetNextOccurrencesRequest {
    fn from(v: NextOccurrencesIn) -> Self {
        Self {
            guid: v.guid,
            count: v.count,
        }
    }
}

impl From<CreateBudgetIn> for pb::CreateBudgetRequest {
    fn from(v: CreateBudgetIn) -> Self {
        Self {
            name: v.name,
            description: v.description,
            num_periods: v.num_periods,
            recurrence: Some(v.recurrence.into()),
        }
    }
}

impl From<GetBudgetAmountIn> for pb::GetBudgetAmountRequest {
    fn from(v: GetBudgetAmountIn) -> Self {
        Self {
            budget_guid: v.budget_guid,
            account: Some(v.account.into()),
            period: v.period,
        }
    }
}

impl From<SetBudgetAmountIn> for pb::SetBudgetAmountRequest {
    fn from(v: SetBudgetAmountIn) -> Self {
        Self {
            budget_guid: v.budget_guid,
            account: Some(v.account.into()),
            period: v.period,
            amount: wrap(v.amount),
        }
    }
}

impl From<CreatePartyIn> for pb::CreatePartyRequest {
    fn from(v: CreatePartyIn) -> Self {
        Self {
            id: v.id,
            name: v.name,
            currency: v.currency,
            notes: v.notes,
            email: v.email,
        }
    }
}

impl From<ListPartiesIn> for pb::ListPartiesRequest {
    fn from(v: ListPartiesIn) -> Self {
        Self {
            include_inactive: v.include_inactive,
        }
    }
}

impl From<CreateInvoiceIn> for pb::CreateInvoiceRequest {
    fn from(v: CreateInvoiceIn) -> Self {
        Self {
            id: v.id,
            owner_guid: v.owner_guid,
            currency: v.currency,
            date_opened: Some(v.date_opened.into()),
            notes: v.notes,
        }
    }
}

impl From<AddInvoiceEntryIn> for pb::AddInvoiceEntryRequest {
    fn from(v: AddInvoiceEntryIn) -> Self {
        Self {
            invoice_guid: v.invoice_guid,
            date: wrap(v.date),
            description: v.description,
            action: v.action,
            quantity: Some(v.quantity.into()),
            price: Some(v.price.into()),
            account: Some(v.account.into()),
        }
    }
}

impl From<PostInvoiceIn> for pb::PostInvoiceRequest {
    fn from(v: PostInvoiceIn) -> Self {
        Self {
            invoice_guid: v.invoice_guid,
            account: Some(v.account.into()),
            post_date: Some(v.post_date.into()),
            due_date: wrap(v.due_date),
            memo: v.memo,
            accumulate_splits: v.accumulate_splits,
        }
    }
}

impl From<ListInvoicesIn> for pb::ListInvoicesRequest {
    fn from(v: ListInvoicesIn) -> Self {
        Self {
            owner_guid: v.owner_guid,
        }
    }
}

impl From<ApplyPaymentIn> for pb::ApplyPaymentRequest {
    fn from(v: ApplyPaymentIn) -> Self {
        Self {
            owner_guid: v.owner_guid,
            posted_account: Some(v.posted_account.into()),
            transfer_account: Some(v.transfer_account.into()),
            amount: Some(v.amount.into()),
            date: Some(v.date.into()),
            memo: v.memo,
            num: v.num,
        }
    }
}

impl From<Empty> for pb::GetBookInfoRequest {
    fn from(_: Empty) -> Self {
        Self {}
    }
}
impl From<Empty> for pb::ListScheduledTransactionsRequest {
    fn from(_: Empty) -> Self {
        Self {}
    }
}
impl From<Empty> for pb::ListBudgetsRequest {
    fn from(_: Empty) -> Self {
        Self {}
    }
}
impl From<GuidIn> for pb::GetTransactionRequest {
    fn from(v: GuidIn) -> Self {
        Self { guid: v.guid }
    }
}
impl From<GuidIn> for pb::DeleteTransactionRequest {
    fn from(v: GuidIn) -> Self {
        Self { guid: v.guid }
    }
}
impl From<GuidIn> for pb::GetPartyRequest {
    fn from(v: GuidIn) -> Self {
        Self { guid: v.guid }
    }
}
impl From<GuidIn> for pb::GetInvoiceRequest {
    fn from(v: GuidIn) -> Self {
        Self { guid: v.guid }
    }
}

// ---------------------------------------------------------------- salidas
//
// Los strings vacíos y los campos ausentes se omiten para no gastar contexto.

output!(BookInfo {
    pub uri: String,
    pub gnucash_version: String,
    /// "persistent" o "per-request".
    pub session_mode: String,
    /// El daemon rechaza toda escritura.
    pub read_only: bool,
    pub root_account_guid: String,
    pub account_count: i32,
});

output!(Account {
    pub guid: String,
    pub name: String,
    pub full_name: String,
    #[serde(rename = "type")]
    pub kind: Short<pb::AccountType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commodity: Option<Commodity>,
    /// Ausente si es de primer nivel.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub parent_guid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub code: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Cuenta agrupadora: no admite movimientos.
    pub placeholder: bool,
    pub hidden: bool,
    /// Saldo propio, sin subcuentas, en el commodity de la cuenta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
    /// Saldo con subcuentas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_balance: Option<Amount>,
});

output!(Accounts {
    pub accounts: Vec<Account>,
});

output!(RegisterEntry {
    pub split_guid: String,
    pub transaction_guid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_date: Option<Day>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub num: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub memo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    /// Cuenta de contrapartida. Ausente si la transacción tiene más de dos
    /// splits.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transfer_account: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub transfer_account_guid: String,
    pub split_count: i32,
    /// "n", "c", "y", "f" o "v" (anulada).
    pub reconcile_state: String,
    /// En el commodity de la cuenta: positivo = débito, negativo = crédito.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    /// En la moneda de la transacción.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Amount>,
    /// Saldo de la cuenta después de este movimiento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
});

output!(Register {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    /// Saldo antes de `from_date`, aunque `truncated` sea true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opening_balance: Option<Amount>,
    /// En orden cronológico.
    pub entries: Vec<RegisterEntry>,
    /// Saldo al final del rango.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closing_balance: Option<Amount>,
    /// Movimientos que hay en el rango pedido.
    pub total_entries: usize,
    /// Faltan los más antiguos: acota las fechas o sube `limit`.
    pub truncated: bool,
});

output!(Balance {
    pub account_guid: String,
    pub account_full_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commodity: Option<Commodity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_of: Option<Day>,
    pub include_subaccounts: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
    /// Splits compensados o conciliados, a hoy (no a `as_of`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cleared: Option<Amount>,
    /// Splits conciliados, a hoy (no a `as_of`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reconciled: Option<Amount>,
});

output!(Split {
    pub guid: String,
    pub account_guid: String,
    pub account_full_name: String,
    /// En la moneda de la transacción.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Amount>,
    /// En el commodity de la cuenta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub memo: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    /// "n", "c", "y", "f" o "v" (anulada).
    pub reconcile_state: String,
});

output!(Transaction {
    pub guid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_date: Option<Day>,
    pub currency: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub num: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub splits: Vec<Split>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub idempotency_key: String,
    /// Al crear: la clave ya existía y no se creó nada nuevo.
    pub replayed: bool,
});

output!(Transactions {
    /// En el orden pedido.
    pub transactions: Vec<Transaction>,
});

output!(Deleted {
    /// GUID de la transacción borrada.
    pub deleted_guid: String,
});

output!(Price {
    pub guid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commodity: Option<Commodity>,
    pub currency: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<Day>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Amount>,
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
});

output!(Lot {
    pub guid: String,
    pub account_guid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// Suma de las cantidades, en el commodity de la cuenta.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
    /// Tiene splits y su balance es cero.
    pub is_closed: bool,
    pub split_guids: Vec<String>,
});

output!(Lots { pub lots: Vec<Lot>, });

output!(Event {
    /// "Trans", "Account", "Split", "Price"…
    pub entity_type: String,
    pub guid: String,
    #[serde(rename = "type")]
    pub kind: Short<pb::EventType>,
});

output!(Events {
    pub events: Vec<Event>,
    /// Pásalo en la siguiente llamada para recibir lo posterior.
    pub cursor: String,
    /// Se perdieron eventos: relee los datos que te importen y sigue con el
    /// `cursor` nuevo.
    pub lost: bool,
});

output!(Recurrence {
    pub period: Short<pb::PeriodType>,
    pub multiplier: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<Day>,
    pub weekend_adjust: Short<pb::WeekendAdjust>,
});

output!(ScheduledSplit {
    /// Ausente si la cuenta ya no existe.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub account_guid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub account_full_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub memo: String,
});

output!(Scheduled {
    pub guid: String,
    pub name: String,
    pub enabled: bool,
    pub auto_create: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_date: Option<Day>,
    /// Ausente si no tiene fin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_date: Option<Day>,
    /// Ausente si nunca ha ocurrido.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_occurrence: Option<Day>,
    /// 0 = sin límite.
    pub total_occurrences: i32,
    /// Solo tiene sentido si `total_occurrences` > 0.
    pub remaining_occurrences: i32,
    pub schedule: Vec<Recurrence>,
    pub splits: Vec<ScheduledSplit>,
});

output!(ScheduledList {
    pub scheduled_transactions: Vec<Scheduled>,
});

output!(Dates { pub dates: Vec<Day>, });

output!(Budget {
    pub guid: String,
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub num_periods: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recurrence: Option<Recurrence>,
});

output!(Budgets {
    pub budgets: Vec<Budget>,
});

output!(BudgetAmount {
    pub budget_guid: String,
    pub account_guid: String,
    pub account_full_name: String,
    /// Desde 0.
    pub period: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_start: Option<Day>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_end: Option<Day>,
    pub is_set: bool,
    /// Monto presupuestado. Ausente si no está fijado.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<Amount>,
    /// Valor real del periodo, con subcuentas.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Amount>,
});

output!(Party {
    pub guid: String,
    /// Número visible, p. ej. "000001".
    pub id: String,
    pub name: String,
    pub currency: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub email: String,
    pub active: bool,
    /// Saldo abierto: lo que nos debe (cliente) o lo que debemos (proveedor).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<Amount>,
});

output!(Parties {
    pub parties: Vec<Party>,
});

output!(InvoiceEntry {
    pub guid: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<Day>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quantity: Option<Amount>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<Amount>,
    pub account_guid: String,
    pub account_full_name: String,
    /// quantity × price, redondeado como en el documento.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Amount>,
});

output!(Invoice {
    pub guid: String,
    pub id: String,
    /// "Invoice" (cliente), "Bill" (proveedor)…
    #[serde(rename = "type")]
    pub kind: String,
    pub owner_guid: String,
    pub owner_name: String,
    pub owner_is_customer: bool,
    pub currency: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_opened: Option<Day>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub entries: Vec<InvoiceEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<Amount>,
    pub posted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_posted: Option<Day>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_due: Option<Day>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub posted_account_guid: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub posted_transaction_guid: String,
    /// Solo si está publicada.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_due: Option<Amount>,
    pub paid: bool,
});

output!(Invoices {
    pub invoices: Vec<Invoice>,
});

output!(Payment {
    /// Ausente si el motor no creó una transacción.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub transaction: Option<Transaction>,
    /// Saldo abierto del dueño después del pago.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_balance: Option<Amount>,
});

// ---------------------------------------------------------------- contrato -> salida

/// Conversión campo a campo. `field` pasa tal cual, `field?` envuelve un
/// opcional, `field*` una lista, `field%` un enum y `a = b` renombra.
macro_rules! from_pb {
    ($pb:ident => $out:ident { $($body:tt)* }) => {
        impl From<pb::$pb> for $out {
            fn from(v: pb::$pb) -> Self {
                from_pb!(@ v, $out, [] $($body)*)
            }
        }
    };
    (@ $v:ident, $out:ident, [$($done:tt)*]) => { $out { $($done)* } };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident ? , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: wrap($v.$f),] $($rest)*)
    };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident * , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: list($v.$f),] $($rest)*)
    };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident % , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: Short::new($v.$f),] $($rest)*)
    };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident = $g:ident % , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: Short::new($v.$g),] $($rest)*)
    };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident = $g:ident , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: $v.$g,] $($rest)*)
    };
    (@ $v:ident, $out:ident, [$($done:tt)*] $f:ident , $($rest:tt)*) => {
        from_pb!(@ $v, $out, [$($done)* $f: $v.$f,] $($rest)*)
    };
}

from_pb!(BookInfo => BookInfo {
    uri, gnucash_version, session_mode, read_only, root_account_guid, account_count,
});
from_pb!(Account => Account {
    guid, name, full_name, kind = r#type %, commodity?, parent_guid, code, description,
    placeholder, hidden, balance?, total_balance?,
});
from_pb!(ListAccountsResponse => Accounts { accounts*, });
from_pb!(RegisterEntry => RegisterEntry {
    split_guid, transaction_guid, post_date?, num, description, memo, action, transfer_account,
    transfer_account_guid, split_count, reconcile_state, amount?, value?, balance?,
});
from_pb!(Balance => Balance {
    account_guid, account_full_name, commodity?, as_of?, include_subaccounts, balance?, cleared?,
    reconciled?,
});
from_pb!(Split => Split {
    guid, account_guid, account_full_name, value?, amount?, memo, action, reconcile_state,
});
from_pb!(Transaction => Transaction {
    guid, post_date?, currency, num, description, notes, splits*, idempotency_key, replayed,
});
from_pb!(BatchCreateTransactionsResponse => Transactions { transactions*, });
from_pb!(Price => Price { guid, commodity?, currency, date?, value?, source, kind = r#type, });
from_pb!(Lot => Lot { guid, account_guid, title, balance?, is_closed, split_guids, });
from_pb!(ListLotsResponse => Lots { lots*, });
from_pb!(Event => Event { entity_type, guid, kind = r#type %, });
from_pb!(Recurrence => Recurrence { period%, multiplier, start?, weekend_adjust%, });
from_pb!(ScheduledTemplateSplit => ScheduledSplit {
    account_guid, account_full_name, amount?, memo,
});
from_pb!(ScheduledTransaction => Scheduled {
    guid, name, enabled, auto_create, start_date?, end_date?, last_occurrence?, total_occurrences,
    remaining_occurrences, schedule*, splits*,
});
from_pb!(ListScheduledTransactionsResponse => ScheduledList { scheduled_transactions*, });
from_pb!(GetNextOccurrencesResponse => Dates { dates*, });
from_pb!(Budget => Budget { guid, name, description, num_periods, recurrence?, });
from_pb!(ListBudgetsResponse => Budgets { budgets*, });
from_pb!(BudgetAmount => BudgetAmount {
    budget_guid, account_guid, account_full_name, period, period_start?, period_end?, is_set,
    amount?, actual?,
});
from_pb!(Party => Party { guid, id, name, currency, notes, email, active, balance?, });
from_pb!(ListPartiesResponse => Parties { parties*, });
from_pb!(InvoiceEntry => InvoiceEntry {
    guid, date?, description, action, quantity?, price?, account_guid, account_full_name, value?,
});
from_pb!(Invoice => Invoice {
    guid, id, kind = r#type, owner_guid, owner_name, owner_is_customer, currency, date_opened?,
    notes, entries*, total?, posted, date_posted?, date_due?, posted_account_guid,
    posted_transaction_guid, balance_due?, paid,
});
from_pb!(ListInvoicesResponse => Invoices { invoices*, });
from_pb!(PaymentResult => Payment { transaction?, owner_balance?, });

impl Register {
    /// Recorta a los `limit` movimientos más recientes: el contrato no pagina.
    pub fn new(r: pb::AccountRegister, limit: u32) -> Self {
        let total_entries = r.entries.len();
        let skip = total_entries.saturating_sub(limit as usize);
        Self {
            account: wrap(r.account),
            opening_balance: wrap(r.opening_balance),
            entries: r.entries.into_iter().skip(skip).map(Into::into).collect(),
            closing_balance: wrap(r.closing_balance),
            total_entries,
            truncated: skip > 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_registro_conserva_lo_mas_reciente() {
        let entry = |i: i32| pb::RegisterEntry {
            split_guid: i.to_string(),
            ..Default::default()
        };
        let register = |limit| {
            let r = pb::AccountRegister {
                entries: (0..5).map(entry).collect(),
                ..Default::default()
            };
            Register::new(r, limit)
        };
        let r = register(2);
        let guids: Vec<_> = r.entries.iter().map(|e| e.split_guid.as_str()).collect();
        assert_eq!(guids, ["3", "4"]);
        assert!(r.truncated);
        assert_eq!(r.total_entries, 5);
        let r = register(5);
        assert!(!r.truncated);
        assert_eq!(r.entries.len(), 5);
    }
}
