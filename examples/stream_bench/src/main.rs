//! Spike benchmark: stream markdown at token speed into the last row of a long,
//! virtualized chat history and report frame timings.
//!
//! Tunables (env): HISTORY (rows, default 500), CHARS (streamed chars, default
//! 20000), CHUNK (chars per tick, default 6), TICK_MS (default 8).

use std::time::{Duration, Instant};

use forge::kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use forge::kit::component::text::{TextView, TextViewState};
use forge::kit::*;

const SAMPLE: &str = r#"## Plan for the migration

Here is a **summary** of what changes, with `inline code` and a [link](https://example.com).

1. Add the new column with a default.
2. Backfill in batches of 10,000 rows.
3. Flip the read path, then drop the old column.

```rust
fn backfill(conn: &Connection, batch: usize) -> Result<usize> {
    let mut total = 0;
    loop {
        let n = conn.execute("UPDATE items SET v2 = v1 WHERE v2 IS NULL LIMIT ?", [batch])?;
        if n == 0 { break; }
        total += n;
    }
    Ok(total)
}
```

| Step | Risk | Rollback |
|------|------|----------|
| Add column | Low | Drop column |
| Backfill | Medium | Stop job |
| Flip reads | High | Feature flag |

> Note: run the backfill off-peak and watch replication lag.

"#;

fn env(name: &str, default: usize) -> usize {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

struct Bench {
    scroller: Entity<MessageScrollerState>,
    rows: Vec<Entity<TextViewState>>,
    renders: u64,
}

impl Bench {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let history = env("HISTORY", 500);
        let total = env("CHARS", 20_000);
        let chunk = env("CHUNK", 6);
        let tick = Duration::from_millis(env("TICK_MS", 8) as u64);

        let mut rows: Vec<Entity<TextViewState>> = (0..history)
            .map(|_| cx.new(|cx| TextViewState::markdown(SAMPLE, cx)))
            .collect();
        let live = cx.new(|cx| TextViewState::markdown("", cx));
        rows.push(live.clone());
        let scroller = cx.new(|cx| MessageScrollerState::new(rows.len(), cx));

        cx.spawn_in(window, async move |this, cx| {
            // Let the window settle before measuring.
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let before = cx.update(|window, _| window.frame_duration_snapshot()).ok();
            let source: Vec<char> = SAMPLE.chars().cycle().take(total).collect();
            let started = Instant::now();
            let mut worst_push = Duration::ZERO;
            for piece in source.chunks(chunk) {
                let text: String = piece.iter().collect();
                let t = Instant::now();
                live.update(cx, |state, cx| state.push_str(&text, cx));
                worst_push = worst_push.max(t.elapsed());
                cx.background_executor().timer(tick).await;
            }
            let elapsed = started.elapsed();
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let renders = this.read_with(cx, |this, _| this.renders).unwrap_or(0);
            let _ = cx.update(|window, cx| {
                let snap = window.frame_duration_snapshot();
                let ms = |ns: u64| ns as f64 / 1e6;
                println!("history_rows={history} streamed_chars={total} chunk={chunk} tick={tick:?}");
                println!("stream_wall={:.2}s root_renders={renders} worst_push={:.2}ms", elapsed.as_secs_f64(), worst_push.as_secs_f64() * 1e3);
                let d = &snap.draw_duration_histogram;
                let base = before.as_ref().map(|b| b.draw_duration_histogram.len()).unwrap_or(0);
                println!(
                    "draw: frames={} (during stream ~{}) p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
                    d.len(), d.len() - base,
                    ms(d.value_at_quantile(0.5)), ms(d.value_at_quantile(0.95)),
                    ms(d.value_at_quantile(0.99)), ms(d.max())
                );
                let p = &snap.present_interval_histogram;
                println!(
                    "present interval: n={} p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms",
                    p.len(), ms(p.value_at_quantile(0.5)), ms(p.value_at_quantile(0.95)),
                    ms(p.value_at_quantile(0.99)), ms(p.max())
                );
                for f in &snap.by_refresh_interval {
                    println!(
                        "refresh={:?} drawn={} on_time={} late={} missed_refreshes={} unmeasured={}",
                        f.refresh_interval, f.frames_drawn, f.frames_on_time, f.frames_late,
                        f.missed_refreshes, f.frames_unmeasured
                    );
                }
                cx.quit();
            });
        })
        .detach();

        Self { scroller, rows, renders: 0 }
    }
}

impl Render for Bench {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        let rows = self.rows.clone();
        div().size_full().child(
            MessageScroller::new("chat", self.scroller.clone(), move |ix, _, _| {
                div().p_3().child(TextView::new(&rows[ix]))
            })
            .size_full(),
        )
    }
}

fn main() {
    forge::run(Bench::new);
}
