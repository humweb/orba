//! A data app: a searchable, sortable table of records with a detail
//! panel, and a live activity log. A starting point for admin consoles,
//! database tools and dashboards.
//!
//! Where to go from here:
//! - Load real rows in `Records::new`, from a database with
//!   `forge::grid::query` or from an API.
//! - Refresh on a timer with `grid.set_rows(...)`, which keeps the user's
//!   sort, search and place.
//! - Feed the log from a process or a stream with `logs.push(...)`.

use forge::Forge;
use forge::grid::{Cell, DataGrid, GridColumn, GridEvent};
use forge::icons::Lucide;
use forge::kit::*;
use forge::logs::LogView;
use forge::shell::AppShell;
use forge::ui::description_list::DescriptionList;
use forge::ui::input::{Input, InputEvent, InputState};
use forge::ui::{ActiveTheme as _, Sizable as _, StyledExt as _, resizable_panel, v_resizable};

const APP_NAME: &str = "Template App";

struct Records {
    grid: Entity<DataGrid>,
    search: Entity<InputState>,
    /// The chosen record: each column's title and value.
    chosen: Vec<(SharedString, Cell)>,
    _subscriptions: Vec<Subscription>,
}

impl Records {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        let columns = vec![
            GridColumn::new("id", "ID"),
            GridColumn::new("name", "Name").width(220.),
            GridColumn::new("status", "Status"),
            GridColumn::new("amount", "Amount"),
        ];
        // Sample rows. Replace with the app's own.
        let rows = (1..=500i64)
            .map(|n| vec![n.into(), format!("Record {n}").into(), ["open", "closed", "waiting"][n as usize % 3].into(), (n as f64 * 12.5).into()])
            .collect();
        grid.update(cx, |grid, cx| grid.set_data(columns, rows, cx));

        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search\u{2026}"));
        let subscriptions = vec![
            cx.subscribe(&grid, |this, grid, event: &GridEvent, cx| {
                if let GridEvent::RowSelected(row) = event {
                    let grid = grid.read(cx);
                    let titles = grid.columns(cx).into_iter().map(|column| column.title);
                    this.chosen = titles.zip(grid.row(*row, cx).unwrap_or_default()).collect();
                    cx.notify();
                }
            }),
            cx.subscribe(&search, |this, search, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = search.read(cx).value().to_string();
                    this.grid.update(cx, |grid, cx| grid.set_filter(&text, cx));
                }
            }),
        ];
        Self { grid, search, chosen: Vec::new(), _subscriptions: subscriptions }
    }
}

impl Render for Records {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let detail = if self.chosen.is_empty() {
            div().text_sm().text_color(cx.theme().muted_foreground).child("Choose a record to see it here.").into_any_element()
        } else {
            self.chosen.iter().fold(DescriptionList::horizontal().columns(2), |list, (title, cell)| list.item(title.clone(), cell.text(), 1)).into_any_element()
        };
        div()
            .v_flex()
            .size_full()
            .child(
                div()
                    .h_flex()
                    .items_center()
                    .gap_3()
                    .p_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(div().font_semibold().child("Records"))
                    .child(div().w(px(280.)).child(Input::new(&self.search).small())),
            )
            .child(div().flex_1().min_h_0().child(
                v_resizable("records-and-detail").child(resizable_panel().child(self.grid.clone())).child(resizable_panel().size(px(170.)).child(div().p_3().child(detail))),
            ))
    }
}

fn activity(window: &mut Window, cx: &mut App) -> AnyView {
    let logs = cx.new(|cx| LogView::new(window, cx));
    logs.update(cx, |logs, cx| {
        logs.extend(["INFO  app started", "INFO  loaded 500 records", "WARN  this is sample activity; push your own lines here"], cx);
    });
    logs.into()
}

fn main() {
    Forge::new(APP_NAME).run(|window, cx| {
        AppShell::new(APP_NAME, window, cx)
            .page("records", "Records", |window, cx| cx.new(|cx| Records::new(window, cx)).into())
            .icon(Lucide::Table)
            .page("activity", "Activity", activity)
            .icon(Lucide::ScrollText)
    });
}
