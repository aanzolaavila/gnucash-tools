//! Estado de la TUI y manejo de teclas, sin E/S.
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::widgets::TableState;

use crate::form::{Field, TxForm};
use crate::pb::{Account, AccountRegister, BookInfo, CreateTransactionRequest, Date};
use crate::tree::AccountTree;

/// Lo que `main` debe pedir al servidor tras una tecla.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    None,
    Quit,
    /// Recargar el árbol de cuentas (y el registro abierto, si hay).
    Refresh,
    OpenRegister(String),
    CreateTransaction(Box<CreateTransactionRequest>),
    DeleteTransaction(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Accounts,
    Register,
}

/// Registro de una cuenta abierto en su pestaña.
#[derive(Debug)]
pub struct RegisterView {
    pub register: AccountRegister,
    pub table: TableState,
    pub form: Option<TxForm>,
    /// Transacción pendiente de confirmar su borrado.
    pub confirm_delete: Option<String>,
}

impl RegisterView {
    pub fn account(&self) -> Account {
        self.register.account.clone().unwrap_or_default()
    }
}

#[derive(Debug)]
pub struct App {
    pub book: Option<BookInfo>,
    pub tree: AccountTree,
    pub accounts_table: TableState,
    pub register: Option<RegisterView>,
    pub tab: Tab,
    pub status: String,
    pub today: Date,
    pub show_help: bool,
}

impl App {
    pub fn new(today: Date) -> Self {
        Self {
            book: None,
            tree: AccountTree::default(),
            accounts_table: TableState::default().with_selected(Some(0)),
            register: None,
            tab: Tab::Accounts,
            status: "Conectando…".into(),
            today,
            show_help: false,
        }
    }

    pub fn set_accounts(&mut self, accounts: Vec<Account>) {
        let selected = self.selected_account().map(|a| a.guid.clone());
        self.tree.replace(accounts);
        let row = selected
            .and_then(|g| {
                self.tree
                    .rows
                    .iter()
                    .position(|r| self.tree.accounts[r.index].guid == g)
            })
            .unwrap_or(0);
        self.accounts_table.select(Some(row));
    }

    /// Abre (o refresca) el registro, conservando el formulario en curso.
    pub fn set_register(&mut self, register: AccountRegister) {
        let n = register.entries.len();
        let same = self.register.as_ref().is_some_and(|r| {
            r.register.account.as_ref().map(|a| &a.guid)
                == register.account.as_ref().map(|a| &a.guid)
        });
        let (form, selected) = match self.register.take() {
            Some(old) if same => (old.form, old.table.selected()),
            _ => (None, None),
        };
        // Como GnuCash: el cursor arranca en la última transacción.
        let sel = selected.filter(|&s| s < n).or(n.checked_sub(1));
        self.register = Some(RegisterView {
            register,
            table: TableState::default().with_selected(sel),
            form,
            confirm_delete: None,
        });
        self.tab = Tab::Register;
    }

    pub fn selected_account(&self) -> Option<&Account> {
        self.tree
            .account(self.accounts_table.selected().unwrap_or(0))
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && key.code == KeyCode::Char('q') {
            return Action::Quit;
        }
        if self.show_help {
            self.show_help = false;
            return Action::None;
        }
        if self.register.as_ref().is_some_and(|r| r.form.is_some()) && self.tab == Tab::Register {
            return self.handle_form_key(key);
        }
        if let Some(guid) = self.register.as_mut().and_then(|r| r.confirm_delete.take()) {
            return if matches!(key.code, KeyCode::Char('s' | 'S' | 'y' | 'Y')) {
                Action::DeleteTransaction(guid)
            } else {
                self.status = "Borrado cancelado".into();
                Action::None
            };
        }
        match key.code {
            KeyCode::Char('q') => return Action::Quit,
            KeyCode::F(1) | KeyCode::Char('?') => {
                self.show_help = true;
                return Action::None;
            }
            KeyCode::F(5) => return Action::Refresh,
            KeyCode::Char('r') if ctrl => return Action::Refresh,
            KeyCode::PageDown | KeyCode::PageUp if ctrl => {
                self.switch_tab();
                return Action::None;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                self.switch_tab();
                return Action::None;
            }
            _ => {}
        }
        match self.tab {
            Tab::Accounts => self.handle_accounts_key(key),
            Tab::Register => self.handle_register_key(key),
        }
    }

    fn switch_tab(&mut self) {
        self.tab = match self.tab {
            Tab::Accounts if self.register.is_some() => Tab::Register,
            _ => Tab::Accounts,
        };
    }

    fn handle_accounts_key(&mut self, key: KeyEvent) -> Action {
        let len = self.tree.rows.len();
        let sel = self.accounts_table.selected().unwrap_or(0);
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => {
                self.accounts_table
                    .select(Some((sel + 1).min(len.saturating_sub(1))));
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.accounts_table.select(Some(sel.saturating_sub(1)));
            }
            KeyCode::Home => self.accounts_table.select(Some(0)),
            KeyCode::End => self.accounts_table.select(Some(len.saturating_sub(1))),
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('+') => {
                self.tree.set_expanded(sel, true);
            }
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('-') => {
                match self.tree.rows.get(sel) {
                    Some(r) if r.expanded => self.tree.set_expanded(sel, false),
                    _ => {
                        if let Some(p) = self.tree.parent_row(sel) {
                            self.accounts_table.select(Some(p));
                        }
                    }
                }
            }
            KeyCode::Enter | KeyCode::Char('o') => {
                if let Some(a) = self.selected_account().cloned() {
                    self.status = format!("Abriendo {}…", a.full_name);
                    return Action::OpenRegister(a.guid);
                }
            }
            _ => {}
        }
        Action::None
    }

    fn handle_register_key(&mut self, key: KeyEvent) -> Action {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let today = self.today;
        let Some(reg) = self.register.as_mut() else {
            return Action::None;
        };
        let len = reg.register.entries.len();
        let sel = reg.table.selected();
        match key.code {
            KeyCode::Esc => {
                self.tab = Tab::Accounts;
            }
            KeyCode::Char('w') if ctrl => {
                self.register = None;
                self.tab = Tab::Accounts;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                reg.table
                    .select(Some(sel.map_or(0, |s| (s + 1).min(len.saturating_sub(1)))));
            }
            KeyCode::Up | KeyCode::Char('k') => {
                reg.table.select(Some(sel.unwrap_or(0).saturating_sub(1)));
            }
            KeyCode::Home => reg.table.select(Some(0)),
            KeyCode::End => reg.table.select(len.checked_sub(1)),
            KeyCode::Char('n') | KeyCode::Insert => {
                reg.form = Some(TxForm::new(&today));
                self.status =
                    "Nueva transacción: Tab cambia de campo, Enter registra, Esc cancela".into();
            }
            KeyCode::Char('d') if ctrl => return self.ask_delete(),
            KeyCode::Delete => return self.ask_delete(),
            _ => {}
        }
        Action::None
    }

    fn ask_delete(&mut self) -> Action {
        let Some(reg) = self.register.as_mut() else {
            return Action::None;
        };
        let Some(e) = reg
            .table
            .selected()
            .and_then(|s| reg.register.entries.get(s))
        else {
            return Action::None;
        };
        self.status = format!("¿Borrar la transacción \"{}\"? (s/n)", e.description);
        reg.confirm_delete = Some(e.transaction_guid.clone());
        Action::None
    }

    fn handle_form_key(&mut self, key: KeyEvent) -> Action {
        let Some(reg) = self.register.as_mut() else {
            return Action::None;
        };
        let account = reg.account();
        let Some(form) = reg.form.as_mut() else {
            return Action::None;
        };
        match key.code {
            KeyCode::Esc => {
                reg.form = None;
                self.status = "Transacción cancelada".into();
            }
            KeyCode::Tab | KeyCode::Down => {
                complete_transfer(form, &self.tree);
                form.next();
            }
            KeyCode::BackTab | KeyCode::Up => {
                complete_transfer(form, &self.tree);
                form.prev();
            }
            KeyCode::Backspace => form.backspace(),
            KeyCode::Enter => {
                complete_transfer(form, &self.tree);
                let transfer = self
                    .tree
                    .find_by_full_name(form.get(Field::Transfer))
                    .map(|a| a.guid.clone())
                    .unwrap_or_default();
                let currency = account
                    .commodity
                    .as_ref()
                    .map(|c| c.mnemonic.clone())
                    .unwrap_or_default();
                if transfer.is_empty() && !form.get(Field::Transfer).is_empty() {
                    self.status = format!("No existe la cuenta {:?}", form.get(Field::Transfer));
                    return Action::None;
                }
                match form.to_request(&account.guid, &currency, &transfer) {
                    Ok(req) => {
                        self.status = "Registrando transacción…".into();
                        return Action::CreateTransaction(Box::new(req));
                    }
                    Err(e) => self.status = format!("Error: {e}"),
                }
            }
            KeyCode::Char(c) => form.input(c),
            _ => {}
        }
        Action::None
    }

    /// Tras crear la transacción: cierra el formulario.
    pub fn transaction_created(&mut self, description: &str) {
        if let Some(r) = self.register.as_mut() {
            r.form = None;
        }
        self.status = format!("Transacción registrada: {description}");
    }
}

/// Autocompleta la cuenta de transferencia como el "quickfill" de GnuCash:
/// si el texto es prefijo (sin distinguir mayúsculas) de una sola cuenta,
/// lo reemplaza por su nombre completo.
fn complete_transfer(form: &mut TxForm, tree: &AccountTree) {
    if form.focused() != Field::Transfer {
        return;
    }
    let text = form.get(Field::Transfer).to_lowercase();
    if text.is_empty() || tree.find_by_full_name(&text).is_some() {
        return;
    }
    let mut matches = tree
        .accounts
        .iter()
        .filter(|a| !a.full_name.is_empty() && a.full_name.to_lowercase().starts_with(&text));
    if let (Some(a), None) = (matches.next(), matches.next()) {
        let name = a.full_name.clone();
        form.set(Field::Transfer, name);
    }
}
