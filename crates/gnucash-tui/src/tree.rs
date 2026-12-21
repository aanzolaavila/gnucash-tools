//! Árbol de cuentas: de la lista plana de `ListAccounts` a filas visibles.
use std::collections::{HashMap, HashSet};

use crate::pb::{Account, AccountType};

/// Fila visible del árbol.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub index: usize, // en `AccountTree::accounts`
    pub depth: usize,
    pub has_children: bool,
    pub expanded: bool,
}

#[derive(Debug, Default)]
pub struct AccountTree {
    pub accounts: Vec<Account>,
    children: HashMap<String, Vec<usize>>, // parent_guid ("" = primer nivel)
    collapsed: HashSet<String>,
    pub rows: Vec<Row>,
}

impl AccountTree {
    pub fn new(accounts: Vec<Account>) -> Self {
        let mut t = Self {
            accounts,
            ..Self::default()
        };
        t.reindex();
        t
    }

    /// Reemplaza las cuentas conservando qué ramas estaban colapsadas.
    pub fn replace(&mut self, accounts: Vec<Account>) {
        self.accounts = accounts;
        self.reindex();
    }

    fn reindex(&mut self) {
        // La raíz no se muestra: sus hijas quedan en el primer nivel.
        let known: HashSet<&str> = self
            .accounts
            .iter()
            .filter(|a| a.r#type != AccountType::Root as i32)
            .map(|a| a.guid.as_str())
            .collect();
        let mut children: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, a) in self.accounts.iter().enumerate() {
            if a.r#type == AccountType::Root as i32 {
                continue;
            }
            // Un padre desconocido (p. ej. la raíz) cuelga del primer nivel.
            let parent = if known.contains(a.parent_guid.as_str()) {
                a.parent_guid.clone()
            } else {
                String::new()
            };
            children.entry(parent).or_default().push(i);
        }
        for v in children.values_mut() {
            v.sort_by(|&a, &b| self.accounts[a].name.cmp(&self.accounts[b].name));
        }
        self.children = children;
        self.rebuild_rows();
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        let mut stack: Vec<(usize, usize)> = self
            .children
            .get("")
            .map(|v| v.iter().rev().map(|&i| (i, 0)).collect())
            .unwrap_or_default();
        while let Some((i, depth)) = stack.pop() {
            let guid = &self.accounts[i].guid;
            let kids = self.children.get(guid);
            let has_children = kids.is_some_and(|k| !k.is_empty());
            let expanded = has_children && !self.collapsed.contains(guid);
            rows.push(Row {
                index: i,
                depth,
                has_children,
                expanded,
            });
            if expanded {
                for &k in kids.into_iter().flatten().rev() {
                    stack.push((k, depth + 1));
                }
            }
        }
        self.rows = rows;
    }

    pub fn account(&self, row: usize) -> Option<&Account> {
        self.rows.get(row).map(|r| &self.accounts[r.index])
    }

    pub fn set_expanded(&mut self, row: usize, expanded: bool) {
        let Some(r) = self.rows.get(row) else { return };
        if !r.has_children {
            return;
        }
        let guid = self.accounts[r.index].guid.clone();
        if expanded {
            self.collapsed.remove(&guid);
        } else {
            self.collapsed.insert(guid);
        }
        self.rebuild_rows();
    }

    /// Fila del padre de `row`, si es visible.
    pub fn parent_row(&self, row: usize) -> Option<usize> {
        let depth = self.rows.get(row)?.depth;
        (0..row).rev().find(|&i| self.rows[i].depth + 1 == depth)
    }

    pub fn find_by_full_name(&self, name: &str) -> Option<&Account> {
        self.accounts
            .iter()
            .find(|a| a.full_name.eq_ignore_ascii_case(name))
    }
}

/// Nombre del tipo de cuenta como en la columna "Tipo" de GnuCash.
pub fn type_label(t: i32) -> &'static str {
    match AccountType::try_from(t).unwrap_or(AccountType::Unspecified) {
        AccountType::Bank => "Banco",
        AccountType::Cash => "Efectivo",
        AccountType::Asset => "Activo",
        AccountType::Credit => "Tarjeta de crédito",
        AccountType::Liability => "Pasivo",
        AccountType::Stock => "Acciones",
        AccountType::Mutual => "Fondo mutuo",
        AccountType::Currency => "Divisa",
        AccountType::Income => "Ingreso",
        AccountType::Expense => "Gasto",
        AccountType::Equity => "Patrimonio",
        AccountType::Receivable => "Por cobrar",
        AccountType::Payable => "Por pagar",
        AccountType::Root => "Raíz",
        AccountType::Trading => "Comercial",
        AccountType::Unspecified => "",
    }
}
