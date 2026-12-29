//! Transacciones programadas (`SchedXaction.h`, `SX-book.h`) y recurrencias
//! (`Recurrence.h`), que también usan los presupuestos.
//!
//! Una transacción programada guarda su plantilla como en la GUI: una
//! transacción cuyos splits viven en la cuenta plantilla de la SX y llevan en
//! slots KVP `sched-xaction/*` la cuenta real y el monto (fórmula y numérico).
use std::ffi::{CStr, c_void};
use std::fmt;
use std::marker::PhantomData;
use std::ptr::NonNull;

use gnucash_sys as sys;

use crate::account::{Account, PostableAccount};
use crate::book::{Book, Mode, Writable};
use crate::commodity::Currency;
use crate::error::{Error, Result};
use crate::ffi;
use crate::types::{Date, Guid, Numeric};

// ---------------------------------------------------------------- Recurrence

/// Unidad de una recurrencia (`PeriodType` de GnuCash).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PeriodType {
    Once,
    Day,
    Week,
    #[default]
    Month,
    /// Último día de cada mes.
    EndOfMonth,
    /// N-ésimo día de la semana del mes (p. ej. segundo martes).
    NthWeekday,
    /// Último día de la semana del mes (p. ej. último viernes).
    LastWeekday,
    Year,
}

impl PeriodType {
    fn to_sys(self) -> sys::PeriodType {
        match self {
            Self::Once => sys::PERIOD_ONCE,
            Self::Day => sys::PERIOD_DAY,
            Self::Week => sys::PERIOD_WEEK,
            Self::Month => sys::PERIOD_MONTH,
            Self::EndOfMonth => sys::PERIOD_END_OF_MONTH,
            Self::NthWeekday => sys::PERIOD_NTH_WEEKDAY,
            Self::LastWeekday => sys::PERIOD_LAST_WEEKDAY,
            Self::Year => sys::PERIOD_YEAR,
        }
    }
    /// Lectura total: un valor desconocido es `None`, nunca UB.
    fn from_sys(p: sys::PeriodType) -> Option<Self> {
        Some(match p {
            sys::PERIOD_ONCE => Self::Once,
            sys::PERIOD_DAY => Self::Day,
            sys::PERIOD_WEEK => Self::Week,
            sys::PERIOD_MONTH => Self::Month,
            sys::PERIOD_END_OF_MONTH => Self::EndOfMonth,
            sys::PERIOD_NTH_WEEKDAY => Self::NthWeekday,
            sys::PERIOD_LAST_WEEKDAY => Self::LastWeekday,
            sys::PERIOD_YEAR => Self::Year,
            _ => return None,
        })
    }
}

/// Ajuste cuando una ocurrencia cae en fin de semana.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeekendAdjust {
    #[default]
    None,
    /// Al día hábil anterior.
    Back,
    /// Al día hábil siguiente.
    Forward,
}

impl WeekendAdjust {
    fn to_sys(self) -> sys::WeekendAdjust {
        match self {
            Self::None => sys::WEEKEND_ADJ_NONE,
            Self::Back => sys::WEEKEND_ADJ_BACK,
            Self::Forward => sys::WEEKEND_ADJ_FORWARD,
        }
    }
    fn from_sys(w: sys::WeekendAdjust) -> Self {
        match w {
            sys::WEEKEND_ADJ_BACK => Self::Back,
            sys::WEEKEND_ADJ_FORWARD => Self::Forward,
            _ => Self::None,
        }
    }
}

/// Recurrencia: cada `multiplier` `period`, empezando en `start` (que fija la
/// fase: día del mes, día de la semana…).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recurrence {
    pub period: PeriodType,
    pub multiplier: u16,
    pub start: Date,
    pub weekend_adjust: WeekendAdjust,
}

impl Recurrence {
    /// Mensual desde `start`.
    pub fn monthly(start: Date) -> Self {
        Self {
            period: PeriodType::Month,
            multiplier: 1,
            start,
            weekend_adjust: WeekendAdjust::None,
        }
    }

    fn validate(&self) -> Result<()> {
        if self.multiplier == 0 && self.period != PeriodType::Once {
            return Err(Error::invalid("recurrence.multiplier must be >= 1"));
        }
        // Máximos del editor de la GUI: al abrir la SX recortaría un valor mayor
        // (ADR 0005, G8). Los años los muestra como meses.
        let max = match self.period {
            PeriodType::Once => return Ok(()),
            PeriodType::Day => 731,
            PeriodType::Year => 100 / 12,
            _ => 100,
        };
        if self.multiplier > max {
            return Err(Error::invalid(format!(
                "recurrence.multiplier must be <= {max} for this period"
            )));
        }
        Ok(())
    }

    /// Primera ocurrencia en `from` o después, si hay alguna.
    fn first_occurrence(self, from: Date) -> Option<Date> {
        let r = self.to_sys();
        let mut day_before = from.to_gdate();
        let mut next = sys::GDate::default();
        // SAFETY: `r`, `day_before` y `next` son locales e inicializados.
        unsafe {
            sys::g_date_subtract_days(&mut day_before, 1);
            sys::g_date_clear(&mut next, 1);
            sys::recurrenceNextInstance(&r, &day_before, &mut next);
        }
        Date::from_gdate(&next)
    }

    /// Construye el `Recurrence` de C con `recurrenceSet`, que normaliza las
    /// combinaciones (p. ej. el quinto martes pasa a "último martes").
    pub(crate) fn to_sys(self) -> sys::Recurrence {
        let mut r = sys::Recurrence::default();
        let g = self.start.to_gdate();
        // SAFETY: `r` y `g` son locales e inicializados.
        unsafe {
            sys::recurrenceSet(
                &mut r,
                self.multiplier.max(1),
                self.period.to_sys(),
                &g,
                self.weekend_adjust.to_sys(),
            )
        };
        r
    }

    /// # Safety
    /// `r` debe apuntar a un `Recurrence` válido.
    pub(crate) unsafe fn from_sys(r: *const sys::Recurrence) -> Option<Self> {
        // SAFETY: garantizado por el contrato; funciones de solo lectura.
        unsafe {
            let start = Date::from_gdate(&sys::recurrenceGetDate(r))?;
            Some(Self {
                period: PeriodType::from_sys(sys::recurrenceGetPeriodType(r))?,
                multiplier: u16::try_from(sys::recurrenceGetMultiplier(r)).unwrap_or(u16::MAX),
                start,
                weekend_adjust: WeekendAdjust::from_sys(sys::recurrenceGetWeekendAdjust(r)),
            })
        }
    }
}

// ---------------------------------------------------------------- GValue boxed

/// `GValue` con dueño para tipos boxed de GnuCash (GUID, numeric).
struct BoxedValue(sys::GValue);

impl BoxedValue {
    fn empty() -> Self {
        Self(sys::GValue::default())
    }
    /// # Safety
    /// `ty` debe ser un tipo boxed y `p` apuntar a un valor de ese tipo.
    unsafe fn new(ty: sys::GType, p: *const c_void) -> Self {
        let mut v = Self::empty();
        // SAFETY: valor recién creado; set_boxed copia el contenido.
        unsafe {
            sys::g_value_init(&mut v.0, ty);
            sys::g_value_set_boxed(&mut v.0, p);
        }
        v
    }
    /// Puntero al contenido si el valor es de tipo `ty`.
    fn get(&self, ty: sys::GType) -> Option<*const c_void> {
        if self.0.g_type != ty {
            return None;
        }
        // SAFETY: el valor está inicializado con un tipo boxed.
        let p = unsafe { sys::g_value_get_boxed(&self.0) };
        (!p.is_null()).then_some(p as *const c_void)
    }
}

impl Drop for BoxedValue {
    fn drop(&mut self) {
        if self.0.g_type != 0 {
            // SAFETY: valor inicializado; se libera una sola vez.
            unsafe { sys::g_value_unset(&mut self.0) }
        }
    }
}

const KVP_SX: &CStr = c"sched-xaction";
const KVP_ACCOUNT: &CStr = c"account";
const KVP_CREDIT_FORMULA: &CStr = c"credit-formula";
const KVP_DEBIT_FORMULA: &CStr = c"debit-formula";
const KVP_CREDIT_NUMERIC: &CStr = c"credit-numeric";
const KVP_DEBIT_NUMERIC: &CStr = c"debit-numeric";

/// # Safety
/// `inst` debe ser un `QofInstance` vivo en edición.
unsafe fn set_kvp(inst: *mut sys::QofInstance, key: &CStr, v: *const sys::GValue) {
    // SAFETY: garantizado por el contrato; ruta de 2 componentes.
    unsafe { sys::qof_instance_set_kvp(inst, v, 2, KVP_SX.as_ptr(), key.as_ptr()) }
}

/// # Safety
/// `inst` debe ser un `QofInstance` vivo.
unsafe fn get_kvp(inst: *mut sys::QofInstance, key: &CStr) -> BoxedValue {
    let mut v = BoxedValue::empty();
    // SAFETY: garantizado por el contrato; el motor solo llena `v` si existe.
    unsafe { sys::qof_instance_get_kvp(inst, &mut v.0, 2, KVP_SX.as_ptr(), key.as_ptr()) };
    v
}

/// Monto como fórmula de GnuCash: decimal exacto si el denominador es una
/// potencia de 10, si no `num/denom` (el parser de fórmulas sabe dividir).
fn formula(n: Numeric) -> String {
    let (num, denom) = (n.num().unsigned_abs(), n.denom() as u64);
    let mut digits = 0usize;
    let mut d = denom;
    while d % 10 == 0 {
        d /= 10;
        digits += 1;
    }
    if d != 1 {
        return format!("{num}/{denom}");
    }
    if digits == 0 {
        return num.to_string();
    }
    format!("{}.{:0digits$}", num / denom, num % denom)
}

// ---------------------------------------------------------------- SX

/// Split de la plantilla de una transacción programada.
#[derive(Debug, Clone, Copy)]
pub struct TemplateSplit<'b> {
    pub account: Account<'b>,
    /// Positivo = débito, negativo = crédito, en la moneda de la transacción.
    pub amount: Numeric,
}

/// Split de la plantilla tal como está guardado.
#[derive(Debug, Clone)]
pub struct TemplateSplitInfo<'b> {
    /// `None` si la cuenta referida ya no existe.
    pub account: Option<Account<'b>>,
    pub amount: Numeric,
    pub memo: String,
}

/// Máximo de ocurrencias del editor de la GUI (ADR 0005, G8).
const MAX_OCCURRENCES: u32 = 1000;

/// Transacción programada nueva.
#[derive(Debug, Clone)]
pub struct NewScheduledTransaction<'b> {
    pub name: String,
    pub recurrence: Recurrence,
    /// Primera fecha posible; por defecto, la de la recurrencia.
    pub start: Option<Date>,
    pub end: Option<Date>,
    /// Número total de ocurrencias; `None` = sin límite. Excluye `end`.
    pub occurrences: Option<u32>,
    pub enabled: bool,
    pub auto_create: bool,
    pub currency: Currency<'b>,
    pub description: String,
    pub splits: Vec<TemplateSplit<'b>>,
}

/// Transacción programada del libro. Handle `Copy`, `!Send`.
#[derive(Clone, Copy)]
pub struct ScheduledTransaction<'b> {
    ptr: NonNull<sys::SchedXaction>,
    _b: PhantomData<(&'b (), *mut ())>,
}

impl fmt::Debug for ScheduledTransaction<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScheduledTransaction")
            .field("guid", &self.guid())
            .field("name", &self.name())
            .finish()
    }
}

impl<'b> ScheduledTransaction<'b> {
    /// # Safety
    /// `p` debe ser nulo o una SX viva del libro prestado por `'b`.
    unsafe fn from_raw(p: *mut sys::SchedXaction) -> Option<Self> {
        NonNull::new(p).map(|ptr| Self {
            ptr,
            _b: PhantomData,
        })
    }
    fn raw(self) -> *mut sys::SchedXaction {
        self.ptr.as_ptr()
    }

    pub fn guid(self) -> Guid {
        // SAFETY: SX viva.
        unsafe { Guid::of(self.raw().cast()) }
    }
    pub fn name(self) -> String {
        // SAFETY: SX viva; devuelve su cadena interna, que se copia.
        unsafe { ffi::copy_str(sys::xaccSchedXactionGetName(self.raw())) }
    }
    pub fn start_date(self) -> Option<Date> {
        // SAFETY: SX viva; puntero a su GDate interno.
        unsafe { gdate(sys::xaccSchedXactionGetStartDate(self.raw())) }
    }
    pub fn end_date(self) -> Option<Date> {
        // SAFETY: SX viva.
        unsafe {
            if sys::xaccSchedXactionHasEndDate(self.raw()) == 0 {
                return None;
            }
            gdate(sys::xaccSchedXactionGetEndDate(self.raw()))
        }
    }
    /// Última ocurrencia creada, si hubo alguna.
    pub fn last_occurrence(self) -> Option<Date> {
        // SAFETY: SX viva.
        unsafe { gdate(sys::xaccSchedXactionGetLastOccurDate(self.raw())) }
    }
    /// Total de ocurrencias, si se definió un número.
    pub fn total_occurrences(self) -> Option<u32> {
        // SAFETY: SX viva.
        let n = unsafe { sys::xaccSchedXactionGetNumOccur(self.raw()) };
        u32::try_from(n).ok().filter(|&n| n > 0)
    }
    /// Ocurrencias restantes, si se definió un número.
    pub fn remaining_occurrences(self) -> Option<u32> {
        self.total_occurrences()?;
        // SAFETY: SX viva.
        u32::try_from(unsafe { sys::xaccSchedXactionGetRemOccur(self.raw()) }).ok()
    }
    pub fn is_enabled(self) -> bool {
        // SAFETY: SX viva.
        unsafe { sys::xaccSchedXactionGetEnabled(self.raw()) != 0 }
    }
    pub fn auto_create(self) -> bool {
        let (mut create, mut notify) = (0, 0);
        // SAFETY: SX viva; punteros de salida locales.
        unsafe { sys::xaccSchedXactionGetAutoCreate(self.raw(), &mut create, &mut notify) };
        create != 0
    }
    /// Recurrencias de la SX (la GUI usa una, o varias para "semi-mensual").
    pub fn schedule(self) -> Vec<Recurrence> {
        // SAFETY: lista interna de la SX, no se libera; elementos `Recurrence*`.
        unsafe { ffi::ListIter::new(sys::gnc_sx_get_schedule(self.raw())) }
            // SAFETY: cada elemento es un Recurrence válido.
            .filter_map(|p| unsafe { Recurrence::from_sys(p.cast()) })
            .collect()
    }

    fn template_account(self) -> Option<Account<'b>> {
        // SAFETY: SX viva; la cuenta plantilla es del mismo libro.
        unsafe { Account::from_raw((*self.raw()).template_acct) }
    }

    /// Splits de la plantilla, con la cuenta real y el monto de sus slots.
    pub fn template_splits(self) -> Vec<TemplateSplitInfo<'b>> {
        let Some(tmpl) = self.template_account() else {
            return Vec::new();
        };
        // SAFETY: lista interna de la cuenta plantilla, recorrida de inmediato.
        let splits: Vec<*mut sys::Split> =
            unsafe { ffi::ListIter::new(sys::xaccAccountGetSplitList(tmpl.raw())) }
                .map(|p| p.cast())
                .collect();
        let zero = Numeric::new(0, 1).expect("0/1");
        splits
            .into_iter()
            .map(|sp| {
                let inst: *mut sys::QofInstance = sp.cast();
                // SAFETY: split vivo de la plantilla; los valores boxed se
                // copian antes de soltar el GValue.
                unsafe {
                    let acc = get_kvp(inst, KVP_ACCOUNT);
                    let account = acc.get(sys::gnc_guid_get_type()).and_then(|g| {
                        Account::from_raw(sys::xaccAccountLookup(
                            g.cast(),
                            sys::qof_instance_get_book(inst.cast()),
                        ))
                    });
                    let numeric = |key| {
                        get_kvp(inst, key)
                            .get(sys::gnc_numeric_get_type())
                            .map(|n| Numeric::from_sys(*n.cast::<sys::gnc_numeric>()))
                            .filter(|n| n.denom() > 0)
                            .unwrap_or(zero)
                    };
                    let debit = numeric(KVP_DEBIT_NUMERIC);
                    let credit = numeric(KVP_CREDIT_NUMERIC);
                    let amount = if credit.is_zero() {
                        debit
                    } else {
                        Numeric::new(-credit.num(), credit.denom()).expect("denom > 0")
                    };
                    TemplateSplitInfo {
                        account,
                        amount,
                        memo: ffi::copy_str(sys::xaccSplitGetMemo(sp)),
                    }
                }
            })
            .collect()
    }

    /// Las próximas `n` fechas en que ocurriría, a partir de la última
    /// ocurrencia creada (o del inicio). Respeta fin y número de ocurrencias.
    pub fn next_occurrences(self, n: usize) -> Vec<Date> {
        let mut out = Vec::with_capacity(n.min(1024));
        // SAFETY: SX viva; el estado temporal es una copia nuestra que se
        // destruye al final.
        unsafe {
            let state = sys::gnc_sx_create_temporal_state(self.raw());
            while out.len() < n {
                let g = sys::xaccSchedXactionGetNextInstance(self.raw(), state);
                match Date::from_gdate(&g) {
                    Some(d) => out.push(d),
                    None => break,
                }
                sys::gnc_sx_incr_temporal_state(self.raw(), state);
            }
            sys::gnc_sx_destroy_temporal_state(state);
        }
        out
    }
}

/// # Safety
/// `g` debe ser nulo o un `GDate` válido.
unsafe fn gdate(g: *const sys::GDate) -> Option<Date> {
    // SAFETY: garantizado por el contrato.
    unsafe { g.as_ref() }.and_then(Date::from_gdate)
}

impl<M: Mode> Book<'_, M> {
    /// Transacciones programadas del libro, ordenadas por nombre.
    pub fn scheduled_transactions(&self) -> Vec<ScheduledTransaction<'_>> {
        // SAFETY: libro vivo; las instancias de la colección son SX.
        let mut v: Vec<_> = unsafe { ffi::collection(self.raw(), c"SchedXaction") }
            .into_iter()
            // SAFETY: elementos de la colección SchedXaction.
            .filter_map(|p| unsafe { ScheduledTransaction::from_raw(p.cast()) })
            .collect();
        v.sort_by_cached_key(|s| (s.name(), s.guid().to_string()));
        v
    }

    pub fn scheduled_transaction(&self, guid: Guid) -> Result<ScheduledTransaction<'_>> {
        self.scheduled_transactions()
            .into_iter()
            .find(|s| s.guid() == guid)
            .ok_or_else(|| Error::not_found(format!("scheduled transaction {guid} not found")))
    }
}

impl Book<'_, Writable> {
    /// Crea una transacción programada con su plantilla. Se valida todo antes
    /// de tocar el libro.
    pub fn create_scheduled_transaction<'b>(
        &'b self,
        new: NewScheduledTransaction<'b>,
    ) -> Result<ScheduledTransaction<'b>> {
        self.require_writable()?;
        if new.name.trim().is_empty() {
            return Err(Error::invalid("name is required"));
        }
        new.recurrence.validate()?;
        let start = new.start.unwrap_or(new.recurrence.start);
        if let Some(end) = new.end {
            if end < start {
                return Err(Error::invalid(format!(
                    "end_date {end} is before start_date {start}"
                )));
            }
            if new.occurrences.is_some() {
                return Err(Error::invalid("end_date and occurrences are exclusive"));
            }
        }
        if new.occurrences == Some(0) {
            return Err(Error::invalid("occurrences must be >= 1"));
        }
        if new.occurrences.is_some_and(|n| n > MAX_OCCURRENCES) {
            return Err(Error::invalid(format!(
                "occurrences must be <= {MAX_OCCURRENCES}"
            )));
        }
        // La GUI pregunta en estos dos casos; aquí se rechazan (ADR 0005, C3 y C4).
        if new
            .recurrence
            .first_occurrence(start)
            .is_none_or(|first| new.end.is_some_and(|end| first > end))
        {
            return Err(Error::invalid("the scheduled transaction would never run"));
        }
        if self
            .scheduled_transactions()
            .iter()
            .any(|s| s.name() == new.name)
        {
            return Err(Error::AlreadyExists(format!(
                "a scheduled transaction named '{}' already exists",
                new.name
            )));
        }
        let occurrences = new
            .occurrences
            .map(|n| i32::try_from(n).map_err(|_| Error::invalid("occurrences is too large")))
            .transpose()?;
        if new.splits.len() < 2 {
            return Err(Error::invalid("splits: at least 2 are required"));
        }
        let mut accounts = Vec::with_capacity(new.splits.len());
        let (mut num, mut denom) = (0i128, 1i128);
        for (i, s) in new.splits.iter().enumerate() {
            if s.amount.is_zero() {
                return Err(Error::invalid(format!("splits[{i}].amount must not be 0")));
            }
            let acc = PostableAccount::try_from(s.account)
                .map_err(|e| e.context(&format!("splits[{i}].account")))?;
            accounts.push(acc);
            let (n, d) = (i128::from(s.amount.num()), i128::from(s.amount.denom()));
            num = num * d + n * denom;
            denom *= d;
            let g = gcd(num.abs(), denom).max(1);
            (num, denom) = (num / g, denom / g);
        }
        if num != 0 {
            return Err(Error::invalid(
                "splits: debits and credits must balance (sum of amounts must be 0)",
            ));
        }
        // La GUI no crea sola una transacción que necesita un tipo de cambio
        // (ADR 0005, G7).
        let currency = new.currency.commodity();
        if new.auto_create
            && accounts
                .iter()
                .any(|a| a.account().commodity() != Some(currency))
        {
            return Err(Error::invalid(
                "auto_create is not allowed when an account's commodity differs from the currency",
            ));
        }
        let name = ffi::cstring("name", &new.name)?;
        let description = ffi::cstring("description", &new.description)?;
        let formulas = new
            .splits
            .iter()
            .map(|s| ffi::cstring("formula", &formula(s.amount)))
            .collect::<Result<Vec<_>>>()?;
        let empty = c"";

        self.before_change()?;
        // SAFETY: libro escribible y vivo en este hilo; todos los punteros que
        // se pasan son locales o del libro. La lista de recurrencias pasa a
        // ser de la SX (gnc_sx_set_schedule toma posesión).
        unsafe {
            let book = self.raw();
            let sx = sys::xaccSchedXactionMalloc(book);
            if sx.is_null() {
                return Err(Error::Unavailable("xaccSchedXactionMalloc failed".into()));
            }
            sys::gnc_sx_begin_edit(sx);
            sys::xaccSchedXactionSetName(sx, name.as_ptr());
            let r = sys::g_malloc0(std::mem::size_of::<sys::Recurrence>() as _)
                .cast::<sys::Recurrence>();
            *r = new.recurrence.to_sys();
            sys::gnc_sx_set_schedule(sx, sys::g_list_append(std::ptr::null_mut(), r.cast()));
            let g = start.to_gdate();
            sys::xaccSchedXactionSetStartDate(sx, &g);
            if let Some(end) = new.end {
                let g = end.to_gdate();
                sys::xaccSchedXactionSetEndDate(sx, &g);
            }
            if let Some(n) = occurrences {
                sys::xaccSchedXactionSetNumOccur(sx, n);
            }
            sys::xaccSchedXactionSetEnabled(sx, i32::from(new.enabled));
            sys::xaccSchedXactionSetAutoCreate(sx, i32::from(new.auto_create), 0);
            sys::xaccSchedXactionSetAdvanceCreation(sx, 0);
            sys::xaccSchedXactionSetAdvanceReminder(sx, 0);
            sys::gnc_sx_commit_edit(sx);
            sys::gnc_sxes_add_sx(sys::gnc_book_get_schedxactions(book), sx);

            // Plantilla: splits en la cuenta plantilla, con valor 0 y el monto
            // real en los slots, como la crea el editor de la GUI.
            let tmpl = (*sx).template_acct;
            let t = sys::xaccMallocTransaction(book);
            sys::xaccTransBeginEdit(t);
            sys::xaccTransSetCurrency(t, new.currency.commodity().raw());
            sys::xaccTransSetDatePostedGDate(t, start.to_gdate());
            sys::xaccTransSetDateEnteredSecs(t, sys::gnc_time(std::ptr::null_mut()));
            sys::xaccTransSetDescription(t, description.as_ptr());
            let zero = Numeric::new(0, 1).expect("0/1");
            for ((s, acc), f) in new.splits.iter().zip(&accounts).zip(&formulas) {
                let sp = sys::xaccMallocSplit(book);
                sys::xaccSplitSetParent(sp, t);
                sys::xaccSplitSetAccount(sp, tmpl);
                let inst: *mut sys::QofInstance = sp.cast();
                let guid = acc.account().guid().to_sys();
                let v = BoxedValue::new(
                    sys::gnc_guid_get_type(),
                    (&guid as *const sys::GncGUID).cast(),
                );
                set_kvp(inst, KVP_ACCOUNT, &v.0);
                let abs = Numeric::new(s.amount.num().abs(), s.amount.denom()).expect("denom > 0");
                let (debit, credit, df, cf) = if s.amount.is_negative() {
                    (zero, abs, empty, f.as_c_str())
                } else {
                    (abs, zero, f.as_c_str(), empty)
                };
                for (key, n) in [(KVP_DEBIT_NUMERIC, debit), (KVP_CREDIT_NUMERIC, credit)] {
                    let n = n.to_sys();
                    let v = BoxedValue::new(
                        sys::gnc_numeric_get_type(),
                        (&n as *const sys::gnc_numeric).cast(),
                    );
                    set_kvp(inst, key, &v.0);
                }
                for (key, s) in [(KVP_DEBIT_FORMULA, df), (KVP_CREDIT_FORMULA, cf)] {
                    let v = ffi::GValue::string(s);
                    set_kvp(inst, key, v.as_ptr());
                }
            }
            sys::xaccTransCommitEdit(t);
            ScheduledTransaction::from_raw(sx)
                .ok_or_else(|| Error::Unavailable("xaccSchedXactionMalloc failed".into()))
        }
    }
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formula_is_exact() {
        let n = |a, b| Numeric::new(a, b).unwrap();
        assert_eq!(formula(n(1050, 100)), "10.50");
        assert_eq!(formula(n(-5, 100)), "0.05");
        assert_eq!(formula(n(7, 1)), "7");
        assert_eq!(formula(n(1, 3)), "1/3");
    }
}
