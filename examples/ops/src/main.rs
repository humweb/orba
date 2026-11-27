//! A cluster console in the style of Lens: workloads in a live table, and
//! for the one you pick, its details and a streaming log.
//!
//! ```sh
//! cargo run -p ops
//! ```
//!
//! The cluster is made up, so the example runs anywhere. In a real tool the
//! `Cluster` type is where the Kubernetes or cloud API calls would go; the
//! views would not change.

use std::time::Duration;

use forge::grid::{Cell, DataGrid, GridColumn, GridEvent};
use forge::icons::Lucide;
use forge::kit::component::description_list::DescriptionList;
use forge::kit::component::input::{Input, InputEvent, InputState};
use forge::kit::component::tab::{Tab, TabBar};
use forge::kit::component::{ActiveTheme as _, Sizable as _, StyledExt as _, resizable_panel, v_resizable};
use forge::kit::*;
use forge::logs::LogView;
use forge::shell::AppShell;
use forge::{Forge, notify};

#[derive(Clone)]
struct Pod {
    name: String,
    namespace: &'static str,
    status: &'static str,
    restarts: i64,
    node: String,
    cpu_millis: i64,
    memory_mb: i64,
}

/// A pretend cluster that changes a little every time it is asked.
struct Cluster {
    pods: Vec<Pod>,
    tick: u64,
}

impl Cluster {
    fn new() -> Self {
        let apps = ["api", "web", "worker", "billing", "search", "auth", "ingest", "mailer"];
        let pods = (0..240)
            .map(|n| Pod {
                name: format!("{}-{:05x}", apps[n % apps.len()], 0x7a3f1 + n * 7919),
                namespace: ["production", "staging", "monitoring"][n % 3],
                status: "Running",
                restarts: 0,
                node: format!("node-{}", 1 + n % 6),
                cpu_millis: 20 + (n as i64 * 37) % 400,
                memory_mb: 64 + (n as i64 * 53) % 900,
            })
            .collect();
        Self { pods, tick: 0 }
    }

    /// Moves time on. Returns the name of a pod that has just started failing.
    fn advance(&mut self) -> Option<String> {
        self.tick += 1;
        let tick = self.tick as usize;
        for (n, pod) in self.pods.iter_mut().enumerate() {
            pod.cpu_millis = 20 + ((n * 37 + tick * 13) % 400) as i64;
        }
        // Now and then one pod falls over, and an earlier one recovers.
        let failing = (tick * 17) % self.pods.len();
        let recovering = ((tick + 6) * 17) % self.pods.len();
        self.pods[recovering].status = "Running";
        (tick % 5 == 0).then(|| {
            let pod = &mut self.pods[failing];
            pod.status = "CrashLoopBackOff";
            pod.restarts += 1;
            pod.name.clone()
        })
    }

    fn rows(&self) -> Vec<Vec<Cell>> {
        self.pods
            .iter()
            .map(|pod| vec![pod.name.clone().into(), pod.namespace.into(), pod.status.into(), pod.restarts.into(), pod.cpu_millis.into(), pod.memory_mb.into(), pod.node.clone().into()])
            .collect()
    }
}

struct Pods {
    cluster: Cluster,
    grid: Entity<DataGrid>,
    logs: Entity<LogView>,
    search: Entity<InputState>,
    /// The pod whose details and logs are shown.
    chosen: Option<Pod>,
    /// 0 is logs, 1 is details.
    tab: usize,
    _subscriptions: Vec<Subscription>,
}

impl Pods {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let cluster = Cluster::new();
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        let columns = vec![
            GridColumn::new("name", "Name").width(230.).fixed(),
            GridColumn::new("namespace", "Namespace"),
            GridColumn::new("status", "Status").width(150.),
            GridColumn::new("restarts", "Restarts"),
            GridColumn::new("cpu", "CPU (m)"),
            GridColumn::new("memory", "Memory (MB)"),
            GridColumn::new("node", "Node"),
        ];
        grid.update(cx, |grid, cx| grid.set_data(columns, cluster.rows(), cx));
        let logs = cx.new(|cx| LogView::new(window, cx).capacity(5_000));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search pods\u{2026}"));
        let subscriptions = vec![
            cx.subscribe(&grid, |this, _, event: &GridEvent, cx| {
                if let GridEvent::RowSelected(row) = event {
                    let pod = this.cluster.pods.get(*row).cloned();
                    // A different pod means a different log.
                    if pod.as_ref().map(|pod| &pod.name) != this.chosen.as_ref().map(|pod| &pod.name) {
                        this.logs.update(cx, |logs, cx| logs.clear(cx));
                    }
                    this.chosen = pod;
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
        // The cluster is polled every two seconds for as long as the page lives.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update_in(cx, |this, window, cx| this.refresh(window, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
        Self { cluster, grid, logs, search, chosen: None, tab: 0, _subscriptions: subscriptions }
    }

    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen_row = self.grid.read(cx).selected(cx);
        if let Some(failed) = self.cluster.advance() {
            notify::warning(format!("{failed} is crash-looping"), window, cx);
        }
        let rows = self.cluster.rows();
        self.grid.update(cx, |grid, cx| {
            // New rows keep the sort and the search; the choice is put back.
            grid.set_rows(rows, cx);
            if let Some(row) = chosen_row {
                grid.select(row, cx);
            }
        });
        if let Some(pod) = &self.chosen {
            let tick = self.cluster.tick;
            let failing = self.cluster.pods.iter().any(|current| current.name == pod.name && current.status != "Running");
            let line = if failing {
                format!("2026-11-27T10:{:02}:{:02}Z ERROR {} panicked: connection refused, restarting", tick / 30 % 60, tick * 2 % 60, pod.name)
            } else if tick % 4 == 0 {
                format!("2026-11-27T10:{:02}:{:02}Z WARN  {} slow request took {}ms", tick / 30 % 60, tick * 2 % 60, pod.name, 400 + tick % 300)
            } else {
                format!("2026-11-27T10:{:02}:{:02}Z INFO  {} handled {} requests", tick / 30 % 60, tick * 2 % 60, pod.name, 100 + tick * 7 % 50)
            };
            self.logs.update(cx, |logs, cx| logs.push(line, cx));
        }
        cx.notify();
    }
}

impl Render for Pods {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let toolbar = div()
            .h_flex()
            .items_center()
            .gap_3()
            .p_2()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().font_semibold().child("Pods"))
            .child(div().w(px(280.)).child(Input::new(&self.search).small()))
            .child(div().text_xs().text_color(muted).child("Refreshes every 2 seconds. Click a heading to sort."));

        let tabs = TabBar::new("pod-tabs").selected_index(self.tab).children([Tab::new().label("Logs"), Tab::new().label("Details")]).on_click(cx.listener(
            |this, index: &usize, _, cx| {
                this.tab = *index;
                cx.notify();
            },
        ));
        let detail = match (&self.chosen, self.tab) {
            (None, _) => div().p_3().text_sm().text_color(muted).child("Choose a pod to follow its logs.").into_any_element(),
            (Some(_), 0) => self.logs.clone().into_any_element(),
            (Some(pod), _) => div()
                .p_3()
                .child(
                    DescriptionList::horizontal()
                        .columns(2)
                        .item("Name", pod.name.clone(), 1)
                        .item("Namespace", pod.namespace, 1)
                        .item("Node", pod.node.clone(), 1)
                        .item("Restarts", pod.restarts.to_string(), 1)
                        .item("Memory", format!("{} MB", pod.memory_mb), 1)
                        .item("Image", format!("registry.example/{}:1.4.2", pod.name.split('-').next().unwrap_or_default()), 1),
                )
                .into_any_element(),
        };

        div().v_flex().size_full().child(toolbar).child(
            div().flex_1().min_h_0().child(
                v_resizable("pods-and-detail")
                    .child(resizable_panel().child(self.grid.clone()))
                    .child(resizable_panel().size(px(260.)).child(div().v_flex().size_full().child(tabs).child(div().flex_1().min_h_0().child(detail)))),
            ),
        )
    }
}

/// A page that is one fixed table.
struct Table {
    grid: Entity<DataGrid>,
}

impl Table {
    fn new(columns: Vec<GridColumn>, rows: Vec<Vec<Cell>>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = cx.new(|cx| DataGrid::new(window, cx));
        grid.update(cx, |grid, cx| grid.set_data(columns, rows, cx));
        Self { grid }
    }
}

impl Render for Table {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.grid.clone())
    }
}

fn nodes(window: &mut Window, cx: &mut App) -> AnyView {
    let columns = vec![GridColumn::new("name", "Name"), GridColumn::new("zone", "Zone"), GridColumn::new("cpu", "CPU cores"), GridColumn::new("memory", "Memory (GB)"), GridColumn::new("ready", "Ready")];
    let rows = (1..=6i64).map(|n| vec![format!("node-{n}").into(), ["eu-west-1a", "eu-west-1b", "eu-west-1c"][n as usize % 3].into(), (4 * n).into(), (16 * n).into(), (n != 4).into()]).collect();
    cx.new(|cx| Table::new(columns, rows, window, cx)).into()
}

fn deployments(window: &mut Window, cx: &mut App) -> AnyView {
    let columns = vec![GridColumn::new("name", "Name"), GridColumn::new("namespace", "Namespace"), GridColumn::new("ready", "Ready"), GridColumn::new("image", "Image")];
    let rows = ["api", "web", "worker", "billing", "search", "auth", "ingest", "mailer"]
        .iter()
        .enumerate()
        .map(|(n, app)| vec![(*app).into(), ["production", "staging"][n % 2].into(), format!("{}/{}", 28 + n % 3, 30).into(), format!("registry.example/{app}:1.4.{n}").into()])
        .collect();
    cx.new(|cx| Table::new(columns, rows, window, cx)).into()
}

fn main() {
    Forge::new("Forge Ops").run(|window, cx| {
        AppShell::new("Forge Ops", window, cx)
            .page_in("Workloads", "pods", "Pods", |window, cx| cx.new(|cx| Pods::new(window, cx)).into())
            .icon(Lucide::Box)
            .page_in("Workloads", "deployments", "Deployments", deployments)
            .icon(Lucide::Layers)
            .page_in("Cluster", "nodes", "Nodes", nodes)
            .icon(Lucide::Server)
    });
}
