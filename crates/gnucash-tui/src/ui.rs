//! Dibujo de la TUI: pestañas, árbol de cuentas, registro y barra de estado.
use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Cell, Clear, Paragraph, Row, Table, Tabs};

use crate::app::{App, Tab};
use crate::form::Field;
use crate::money::{format_date, format_nonzero, format_numeric, is_negative, negate};
use crate::pb::Numeric;
use crate::tree::type_label;

pub const SPLIT_TRANSACTION: &str = "-- Split Transaction --";

const HEADER: Style = Style::new().fg(Color::Black).bg(Color::Gray);
const SELECTED: Style = Style::new().bg(Color::Blue).fg(Color::White);

pub fn draw(f: &mut Frame, app: &mut App) {
    let [title, tabs, body, status] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(f.area());

    let book = app
        .book
        .as_ref()
        .map(|b| format!(" — {}", b.uri))
        .unwrap_or_default();
    f.render_widget(
        Paragraph::new(format!(" GnuCash{book}")).style(Style::new().bold().reversed()),
        title,
    );

    let mut titles = vec![Line::from(" Cuentas ")];
    if let Some(r) = &app.register {
        titles.push(Line::from(format!(" {} ", r.account().name)));
    }
    let selected = match app.tab {
        Tab::Accounts => 0,
        Tab::Register => 1,
    };
    f.render_widget(
        Tabs::new(titles)
            .select(selected)
            .highlight_style(Style::new().bold().underlined()),
        tabs,
    );

    match app.tab {
        Tab::Accounts => draw_accounts(f, app, body),
        Tab::Register => draw_register(f, app, body),
    }

    let hints = match app.tab {
        Tab::Accounts => "Enter abrir  ←/→ plegar  Tab pestaña  F5 recargar  F1 ayuda  q salir",
        Tab::Register if app.register.as_ref().is_some_and(|r| r.form.is_some()) => {
            "Tab campo  Enter registrar  Esc cancelar"
        }
        Tab::Register => "n nueva  Supr borrar  Esc cuentas  Ctrl+W cerrar  F5 recargar  q salir",
    };
    let [left, right] = Layout::horizontal([
        Constraint::Fill(1),
        Constraint::Length(hints.chars().count() as u16 + 1),
    ])
    .areas(status);
    f.render_widget(
        Paragraph::new(format!(" {}", app.status)).style(Style::new().reversed()),
        left,
    );
    f.render_widget(
        Paragraph::new(hints).style(Style::new().reversed().dim()),
        right,
    );

    if app.show_help {
        draw_help(f, body);
    }
}

fn money_cell(n: Option<&Numeric>) -> Cell<'static> {
    let n = n.cloned().unwrap_or_default();
    let text = Line::from(format_numeric(&n)).right_aligned();
    let cell = Cell::from(text);
    if is_negative(&n) {
        cell.style(Style::new().fg(Color::Red))
    } else {
        cell
    }
}

fn draw_accounts(f: &mut Frame, app: &mut App, area: Rect) {
    let rows: Vec<Row> = app
        .tree
        .rows
        .iter()
        .map(|r| {
            let a = &app.tree.accounts[r.index];
            let marker = match (r.has_children, r.expanded) {
                (false, _) => "  ",
                (true, true) => "▾ ",
                (true, false) => "▸ ",
            };
            let name = format!("{}{marker}{}", "  ".repeat(r.depth), a.name);
            let commodity = a
                .commodity
                .as_ref()
                .map(|c| c.mnemonic.clone())
                .unwrap_or_default();
            Row::new(vec![
                Cell::from(name),
                Cell::from(type_label(a.r#type)),
                Cell::from(commodity),
                Cell::from(a.description.clone()),
                money_cell(a.balance.as_ref()),
                money_cell(a.total_balance.as_ref()),
            ])
        })
        .collect();
    let header = Row::new(
        [
            "Nombre de la cuenta",
            "Tipo",
            "Mercancía",
            "Descripción",
            "Saldo",
            "Total",
        ]
        .map(Cell::from),
    )
    .style(HEADER);
    let table = Table::new(
        rows,
        [
            Constraint::Fill(3),
            Constraint::Length(18),
            Constraint::Length(9),
            Constraint::Fill(2),
            Constraint::Length(16),
            Constraint::Length(16),
        ],
    )
    .header(header)
    .row_highlight_style(SELECTED)
    .block(Block::new().borders(Borders::TOP));
    f.render_stateful_widget(table, area, &mut app.accounts_table);
}

fn draw_register(f: &mut Frame, app: &mut App, area: Rect) {
    let Some(reg) = app.register.as_mut() else {
        return;
    };
    let form_height = if reg.form.is_some() { 4 } else { 0 };
    let [summary, table_area, form_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(2),
        Constraint::Length(form_height),
    ])
    .areas(area);

    let account = reg.account();
    let close = reg.register.closing_balance.unwrap_or_default();
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw(format!(" {}  ", account.full_name)).bold(),
            Span::raw(format!("Saldo actual: {}", format_numeric(&close))),
        ])),
        summary,
    );

    let rows: Vec<Row> = reg
        .register
        .entries
        .iter()
        .map(|e| {
            let amount = e.amount.unwrap_or_default();
            let (debit, credit) = if is_negative(&amount) {
                (String::new(), format_nonzero(&negate(&amount)))
            } else {
                (format_nonzero(&amount), String::new())
            };
            let transfer = if e.split_count > 2 {
                SPLIT_TRANSACTION.to_string()
            } else {
                e.transfer_account.clone()
            };
            Row::new(vec![
                Cell::from(format_date(e.post_date.as_ref())),
                Cell::from(e.num.clone()),
                Cell::from(e.description.clone()),
                Cell::from(transfer),
                Cell::from(e.reconcile_state.clone()),
                Cell::from(Line::from(debit).right_aligned()),
                Cell::from(Line::from(credit).right_aligned()),
                money_cell(e.balance.as_ref()),
            ])
        })
        .collect();
    let header = Row::new(
        [
            "Fecha",
            "Núm.",
            "Descripción",
            "Transferencia",
            "R",
            "Débito",
            "Crédito",
            "Saldo",
        ]
        .map(Cell::from),
    )
    .style(HEADER);
    let table = Table::new(rows, register_widths())
        .header(header)
        .row_highlight_style(SELECTED)
        .block(Block::new().borders(Borders::TOP));
    f.render_stateful_widget(table, table_area, &mut reg.table);

    if let Some(form) = &reg.form {
        let cells: Vec<Cell> = Field::ALL
            .iter()
            .enumerate()
            .map(|(i, _)| {
                let mut text = form.values[i].clone();
                if i == form.focus {
                    text.push('▏');
                    Cell::from(text).style(Style::new().add_modifier(Modifier::REVERSED))
                } else {
                    Cell::from(text)
                }
            })
            .collect();
        let labels = Row::new(Field::ALL.map(|f| Cell::from(f.label()))).style(Style::new().dim());
        // Columnas del formulario alineadas con las del registro (sin "R" ni "Saldo").
        let widths = [
            Constraint::Length(10),
            Constraint::Length(6),
            Constraint::Fill(3),
            Constraint::Fill(3),
            Constraint::Length(14),
            Constraint::Length(14),
        ];
        let form_table = Table::new(vec![labels, Row::new(cells)], widths).block(
            Block::bordered()
                .title(" Nueva transacción ")
                .border_style(Style::new().yellow()),
        );
        f.render_widget(form_table, form_area);
    }
}

fn register_widths() -> [Constraint; 8] {
    [
        Constraint::Length(10),
        Constraint::Length(6),
        Constraint::Fill(3),
        Constraint::Fill(3),
        Constraint::Length(1),
        Constraint::Length(14),
        Constraint::Length(14),
        Constraint::Length(14),
    ]
}

fn draw_help(f: &mut Frame, area: Rect) {
    let lines = [
        "Atajos",
        "",
        "Cuentas:   ↑/↓ mover   ←/→ plegar/desplegar   Enter abrir registro",
        "Registro:  n / Insert nueva transacción   Supr / Ctrl+D borrar",
        "           Esc volver a cuentas   Ctrl+W cerrar registro",
        "Formulario: Tab / Shift+Tab campo   Enter registrar   Esc cancelar",
        "           La transferencia se autocompleta con el prefijo del nombre",
        "General:   Tab / Ctrl+PgUp/PgDn pestaña   F5 / Ctrl+R recargar",
        "           F1 / ? ayuda   q / Ctrl+Q salir",
    ];
    let w = 72.min(area.width);
    let h = (lines.len() as u16 + 2).min(area.height);
    let r = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines.map(Line::from).to_vec()).block(Block::bordered().title(" Ayuda ")),
        r,
    );
}
