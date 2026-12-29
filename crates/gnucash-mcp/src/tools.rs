//! Las tools: una por RPC, con el nombre del RPC en `snake_case`.
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tonic::transport::Channel;

use crate::client::{Call, Effect, Failure};
use crate::pb;
use crate::pb::account_service_client::AccountServiceClient;
use crate::pb::book_service_client::BookServiceClient;
use crate::pb::budget_service_client::BudgetServiceClient;
use crate::pb::business_service_client::BusinessServiceClient;
use crate::pb::lot_service_client::LotServiceClient;
use crate::pb::price_service_client::PriceServiceClient;
use crate::pb::scheduled_service_client::ScheduledServiceClient;
use crate::pb::transaction_service_client::TransactionServiceClient;
use crate::types::*;

type Output = Pin<Box<dyn Future<Output = Result<Value, Failure>> + Send>>;
type Run = dyn Fn(Call, JsonObject) -> Output + Send + Sync;

/// Lo que se le dice al cliente MCP sobre los efectos de una tool.
#[derive(Debug, Clone, Copy)]
struct Access {
    effect: Effect,
    destructive: bool,
    idempotent: bool,
}

const READ: Access = Access {
    effect: Effect::Read,
    destructive: false,
    idempotent: true,
};
/// Agrega algo; repetirla puede duplicarlo.
const CREATE: Access = Access {
    effect: Effect::Write,
    destructive: false,
    idempotent: false,
};
/// Agrega algo y lleva clave de idempotencia.
const CREATE_KEYED: Access = Access {
    effect: Effect::KeyedWrite,
    destructive: false,
    idempotent: true,
};
/// Borra o reemplaza; repetirla deja el libro igual.
const REPLACE: Access = Access {
    effect: Effect::Write,
    destructive: true,
    idempotent: true,
};
/// No se puede deshacer con el API, y repetirla no es inocuo.
const IRREVERSIBLE: Access = Access {
    effect: Effect::Write,
    destructive: true,
    idempotent: false,
};

#[derive(Clone)]
pub struct ToolDef {
    pub tool: Tool,
    pub effect: Effect,
    run: Arc<Run>,
}

impl fmt::Debug for ToolDef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolDef")
            .field("name", &self.tool.name)
            .field("effect", &self.effect)
            .finish_non_exhaustive()
    }
}

impl ToolDef {
    fn new<I, O, F, Fut>(
        name: &'static str,
        access: Access,
        description: &'static str,
        f: F,
    ) -> Self
    where
        I: DeserializeOwned + JsonSchema + Send + 'static,
        O: Serialize + JsonSchema + 'static,
        F: Fn(Call, I) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<O, Failure>> + Send + 'static,
    {
        let annotations = ToolAnnotations::new()
            .read_only(access.effect == Effect::Read)
            .destructive(access.destructive)
            .idempotent(access.idempotent)
            .open_world(false);
        let f = Arc::new(f);
        let run = move |call: Call, args: JsonObject| -> Output {
            let f = f.clone();
            Box::pin(async move {
                let input: I = serde_path_to_error::deserialize(Value::Object(args))
                    .map_err(|e| Failure::Invalid(e.to_string()))?;
                let output = f(call, input).await?;
                Ok(serde_json::to_value(output).expect("las salidas son serializables"))
            })
        };
        Self {
            tool: Tool::new(name, description, JsonObject::new())
                .with_input_schema::<I>()
                .with_output_schema::<O>()
                .with_annotations(annotations),
            effect: access.effect,
            run: Arc::new(run),
        }
    }

    pub async fn run(&self, call: Call, args: JsonObject) -> Result<Value, Failure> {
        (self.run)(call, args).await
    }
}

/// Tool que solo convierte la entrada, llama al RPC y convierte la salida. El
/// nombre sale del método, así que no puede apuntar a otro RPC.
macro_rules! rpc {
    ($access:ident $client:ident.$method:ident($req:ident): $in:ty => $out:ty, $desc:expr) => {
        ToolDef::new::<$in, $out, _, _>(
            stringify!($method),
            $access,
            $desc,
            |call: Call, input: $in| async move {
                let req = call.request(pb::$req::from(input));
                let res = client($client::new(call.channel)).$method(req).await?;
                Ok(res.into_inner().into())
            },
        )
    };
}

/// Quita el límite de 4 MB por respuesta: un registro largo lo supera, y se
/// recorta después de recibirlo.
trait Unlimited {
    fn unlimited(self) -> Self;
}

macro_rules! unlimited {
    ($($client:ident),* $(,)?) => {
        $(impl Unlimited for $client<Channel> {
            fn unlimited(self) -> Self {
                self.max_decoding_message_size(usize::MAX)
            }
        })*
    };
}
unlimited!(
    AccountServiceClient,
    BookServiceClient,
    BudgetServiceClient,
    BusinessServiceClient,
    LotServiceClient,
    PriceServiceClient,
    ScheduledServiceClient,
    TransactionServiceClient,
);

fn client<C: Unlimited>(c: C) -> C {
    c.unlimited()
}

/// Todas las tools, en el orden del contrato.
pub fn all() -> Vec<ToolDef> {
    vec![
        // Libro
        rpc!(READ BookServiceClient.get_book_info(GetBookInfoRequest): Empty => BookInfo,
            "Datos del libro abierto: ubicación, versión de GnuCash, número de cuentas y si el \
             daemon es de solo lectura."),
        // Cuentas
        rpc!(READ AccountServiceClient.list_accounts(ListAccountsRequest): ListAccountsIn => Accounts,
            "Lista todas las cuentas con su tipo, commodity y saldos (propio y con subcuentas). \
             Buen punto de partida para conocer los nombres completos. Los saldos llevan el signo \
             contable: ingresos, pasivos y patrimonio normalmente son negativos."),
        rpc!(READ AccountServiceClient.get_account(GetAccountRequest): AccountIn => Account,
            "Una cuenta con sus saldos (propio y con subcuentas)."),
        rpc!(CREATE AccountServiceClient.create_account(CreateAccountRequest): CreateAccountIn => Account,
            "Crea una cuenta. El tipo debe ser compatible con el del padre. `stock` y `mutual` \
             llevan un valor (\"NASDAQ:AAPL\"); las demás, una moneda."),
        ToolDef::new(
            "get_account_register",
            READ,
            "Movimientos de una cuenta en orden cronológico, con saldo corrido y cuenta de \
             contrapartida. Devuelve como máximo `limit` (200 por defecto), los más recientes: si \
             `truncated` es true, acota con `from_date` y `to_date`.",
            |call: Call, input: RegisterIn| async move {
                if input.limit == 0 {
                    return Err(Failure::Invalid("limit: debe ser al menos 1".into()));
                }
                let req = call.request(pb::GetAccountRegisterRequest {
                    account: Some(input.account.into()),
                    from_date: input.from_date.map(Into::into),
                    to_date: input.to_date.map(Into::into),
                });
                let res = client(AccountServiceClient::new(call.channel))
                    .get_account_register(req)
                    .await?;
                Ok(Register::new(res.into_inner(), input.limit))
            },
        ),
        rpc!(READ AccountServiceClient.get_balance(GetBalanceRequest): BalanceIn => Balance,
            "Saldo de una cuenta, opcionalmente al final de un día y con subcuentas. Positivo = \
             saldo débito; negativo = saldo crédito."),
        // Transacciones
        rpc!(CREATE_KEYED TransactionServiceClient.create_transaction(CreateTransactionRequest):
            CreateTransactionIn => Transaction,
            "Crea una transacción de partida doble. Los `value` de los splits deben sumar 0: \
             positivo = débito (entra a un activo o es un gasto), negativo = crédito (sale de un \
             activo o es un ingreso). Ejemplo: gastar 12.34 es \"12.34\" en la cuenta de gasto y \
             \"-12.34\" en el banco. Si el commodity de una cuenta no es la moneda de la \
             transacción, su split necesita `amount`. Al reintentar usa la misma \
             `idempotency_key`; `replayed: true` indica que ya existía."),
        rpc!(CREATE_KEYED TransactionServiceClient.batch_create_transactions(BatchCreateTransactionsRequest):
            BatchIn => Transactions,
            "Crea varias transacciones de forma atómica: todas o ninguna. Cada una sigue las \
             reglas de create_transaction y lleva su propia `idempotency_key`; al reintentar el \
             lote, reutiliza las mismas claves."),
        rpc!(READ TransactionServiceClient.get_transaction(GetTransactionRequest): GuidIn => Transaction,
            "Una transacción con todos sus splits."),
        ToolDef::new(
            "delete_transaction",
            REPLACE,
            "Borra una transacción del libro. No se puede deshacer. Rechaza las que tengan splits \
             conciliados.",
            |call: Call, input: GuidIn| async move {
                let deleted_guid = input.guid.clone();
                let req = call.request(pb::DeleteTransactionRequest::from(input));
                TransactionServiceClient::new(call.channel)
                    .delete_transaction(req)
                    .await?;
                Ok(Deleted { deleted_guid })
            },
        ),
        rpc!(REPLACE TransactionServiceClient.set_reconcile_state(SetReconcileStateRequest):
            ReconcileIn => Split,
            "Cambia el estado de conciliación de un split. Quitar el estado \"y\" exige \
             `confirm_unreconcile`."),
        // Precios
        rpc!(REPLACE PriceServiceClient.add_price(AddPriceRequest): AddPriceIn => Price,
            "Registra el precio de un commodity en una moneda para un día. Reemplazar el que ya \
             haya ese día exige `replace_existing`."),
        // Lotes
        rpc!(READ LotServiceClient.list_lots(ListLotsRequest): AccountIn => Lots,
            "Lotes de una cuenta: agrupan splits, p. ej. las compras y ventas de una acción."),
        rpc!(CREATE LotServiceClient.create_lot(CreateLotRequest): CreateLotIn => Lot,
            "Crea un lote vacío en una cuenta."),
        rpc!(REPLACE LotServiceClient.add_split_to_lot(AddSplitToLotRequest): AddSplitToLotIn => Lot,
            "Asigna un split a un lote de su misma cuenta. Si estaba en otro lote, lo saca de él."),
        // Eventos
        ToolDef::new(
            "watch_events",
            READ,
            "Cambios del libro hechos a través del daemon. La primera llamada, sin `cursor`, \
             empieza a escuchar y devuelve un `cursor`; las siguientes lo pasan y reciben los \
             eventos posteriores y un cursor nuevo. Con `wait_seconds` espera si aún no hay \
             ninguno. Los eventos solo traen tipo y GUID. No ve los cambios que otra aplicación \
             haga al archivo.",
            |call: Call, input: WatchIn| async move {
                if input.wait_seconds > MAX_WAIT_SECONDS {
                    return Err(Failure::Invalid(format!(
                        "wait_seconds: el máximo es {MAX_WAIT_SECONDS}"
                    )));
                }
                let wait = Duration::from_secs(input.wait_seconds.into());
                call.events
                    .poll(&call, input.cursor.as_deref(), &input.entity_types, wait)
                    .await
            },
        ),
        // Transacciones programadas
        rpc!(READ ScheduledServiceClient.list_scheduled_transactions(ListScheduledTransactionsRequest):
            Empty => ScheduledList,
            "Transacciones programadas con su recurrencia y su plantilla de splits."),
        rpc!(CREATE ScheduledServiceClient.create_scheduled_transaction(CreateScheduledTransactionRequest):
            CreateScheduledIn => Scheduled,
            "Programa una transacción recurrente. Los `amount` de los splits deben sumar 0. No \
             crea transacciones ahora: lo hace GnuCash cuando corresponda."),
        rpc!(READ ScheduledServiceClient.get_next_occurrences(GetNextOccurrencesRequest):
            NextOccurrencesIn => Dates,
            "Próximas fechas de una transacción programada, desde la última creada o el inicio."),
        // Presupuestos
        rpc!(READ BudgetServiceClient.list_budgets(ListBudgetsRequest): Empty => Budgets,
            "Presupuestos del libro, con su número de periodos y recurrencia."),
        rpc!(CREATE BudgetServiceClient.create_budget(CreateBudgetRequest): CreateBudgetIn => Budget,
            "Crea un presupuesto vacío. Los montos se fijan después con set_budget_amount."),
        rpc!(REPLACE BudgetServiceClient.set_budget_amount(SetBudgetAmountRequest):
            SetBudgetAmountIn => BudgetAmount,
            "Fija el monto presupuestado de una cuenta en un periodo y reemplaza el anterior. Sin \
             `amount`, lo borra."),
        rpc!(READ BudgetServiceClient.get_budget_amount(GetBudgetAmountRequest):
            GetBudgetAmountIn => BudgetAmount,
            "Monto presupuestado y valor real de una cuenta en un periodo."),
        // Negocios
        rpc!(CREATE BusinessServiceClient.create_customer(CreatePartyRequest): CreatePartyIn => Party,
            "Crea un cliente."),
        rpc!(READ BusinessServiceClient.list_customers(ListPartiesRequest): ListPartiesIn => Parties,
            "Lista los clientes con su saldo abierto (lo que nos deben)."),
        rpc!(READ BusinessServiceClient.get_customer(GetPartyRequest): GuidIn => Party,
            "Un cliente con su saldo abierto."),
        rpc!(CREATE BusinessServiceClient.create_vendor(CreatePartyRequest): CreatePartyIn => Party,
            "Crea un proveedor."),
        rpc!(READ BusinessServiceClient.list_vendors(ListPartiesRequest): ListPartiesIn => Parties,
            "Lista los proveedores con su saldo abierto (lo que les debemos)."),
        rpc!(READ BusinessServiceClient.get_vendor(GetPartyRequest): GuidIn => Party,
            "Un proveedor con su saldo abierto."),
        rpc!(CREATE BusinessServiceClient.create_invoice(CreateInvoiceRequest): CreateInvoiceIn => Invoice,
            "Crea una factura vacía y sin publicar, de venta si el dueño es un cliente o de compra \
             si es un proveedor. Después: add_invoice_entry por cada línea y post_invoice."),
        rpc!(CREATE BusinessServiceClient.add_invoice_entry(AddInvoiceEntryRequest):
            AddInvoiceEntryIn => Invoice,
            "Agrega una línea a una factura sin publicar. Repetir la llamada duplica la línea."),
        rpc!(IRREVERSIBLE BusinessServiceClient.post_invoice(PostInvoiceRequest): PostInvoiceIn => Invoice,
            "Publica una factura: crea su transacción en cuentas por cobrar o por pagar. No se \
             puede deshacer con estas tools."),
        rpc!(READ BusinessServiceClient.get_invoice(GetInvoiceRequest): GuidIn => Invoice,
            "Una factura con sus líneas, total y saldo pendiente."),
        rpc!(READ BusinessServiceClient.list_invoices(ListInvoicesRequest): ListInvoicesIn => Invoices,
            "Lista las facturas, de todos o de un solo cliente o proveedor."),
        rpc!(IRREVERSIBLE BusinessServiceClient.apply_payment(ApplyPaymentRequest): ApplyPaymentIn => Payment,
            "Registra un pago de un cliente o a un proveedor y lo aplica a sus facturas abiertas \
             más antiguas. No se puede deshacer con estas tools, y repetir la llamada registra \
             otro pago."),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use prost::Message;

    use super::*;

    fn snake_case(s: &str) -> String {
        let mut out = String::new();
        for c in s.chars() {
            if c.is_ascii_uppercase() && !out.is_empty() {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        }
        out
    }

    #[test]
    fn hay_una_tool_por_cada_rpc() {
        let descriptor =
            prost_types::FileDescriptorSet::decode(pb::FILE_DESCRIPTOR_SET).expect("descriptor");
        let rpcs: BTreeSet<String> = descriptor
            .file
            .iter()
            .flat_map(|f| &f.service)
            .flat_map(|s| &s.method)
            .map(|m| snake_case(m.name()))
            .collect();
        let tools = all();
        let names: BTreeSet<String> = tools.iter().map(|t| t.tool.name.to_string()).collect();
        assert_eq!(names, rpcs);
        assert_eq!(names.len(), tools.len(), "nombres repetidos");
    }

    #[test]
    fn anotaciones_del_adr() {
        let tools = all();
        let named = |f: fn(&ToolDef) -> bool| -> BTreeSet<&str> {
            tools
                .iter()
                .filter(|t| f(t))
                .map(|t| &*t.tool.name)
                .collect()
        };
        assert_eq!(named(|t| t.effect == Effect::Read).len(), 18);
        assert_eq!(named(|t| t.effect != Effect::Read).len(), 17);
        assert_eq!(
            named(|t| t.tool.annotations.as_ref().unwrap().is_destructive()),
            BTreeSet::from([
                "add_price",
                "add_split_to_lot",
                "apply_payment",
                "delete_transaction",
                "post_invoice",
                "set_budget_amount",
                "set_reconcile_state",
            ])
        );
        for t in &tools {
            let hint = t.tool.annotations.as_ref().unwrap().read_only_hint;
            assert_eq!(hint, Some(t.effect == Effect::Read), "{}", t.tool.name);
        }
    }

    #[test]
    fn la_clave_de_idempotencia_es_obligatoria() {
        let tools = all();
        let schema = |name: &str| {
            let t = tools.iter().find(|t| t.tool.name == name).unwrap();
            t.tool.schema_as_json_value()
        };
        let requires_key = |s: &Value| {
            let required = s["required"].as_array().unwrap();
            required.contains(&Value::from("idempotency_key"))
        };
        assert!(requires_key(&schema("create_transaction")));
        let batch = schema("batch_create_transactions");
        assert!(
            requires_key(&batch["$defs"]["CreateTransactionIn"]),
            "{batch}"
        );
    }
}
