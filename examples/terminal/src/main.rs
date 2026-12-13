//! A terminal running the user's shell, in an Orba window.
//!
//! ```sh
//! cargo run -p terminal      # needs Zig 0.15.2 on PATH
//! ```

use orba::Orba;
use orba::kit::*;
use orba::term::{Geometry, SessionConfig, TerminalEvent, TerminalView};

struct Shell {
    terminal: Entity<TerminalView>,
    _events: Subscription,
}

impl Shell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let terminal = cx.new(|cx| {
            let mut view = TerminalView::new(window, cx);
            let mut config = SessionConfig::shell(Geometry { cols: 100, rows: 30, cell_width: 8, cell_height: 16 });
            config.term_program = "orba-example".into();
            if let Err(error) = view.spawn(config, cx) {
                eprintln!("the shell did not start: {error}");
            }
            view
        });
        // The shell's title goes on the window; its end closes the window.
        let events = cx.subscribe_in(&terminal, window, |_, _, event: &TerminalEvent, window, _| match event {
            TerminalEvent::TitleChanged(title) => window.set_window_title(title),
            TerminalEvent::Exited(_) => window.remove_window(),
            TerminalEvent::Bell => {}
        });
        terminal.read(cx).focus_handle(cx).focus(window, cx);
        Self { terminal, _events: events }
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p_2().child(self.terminal.clone())
    }
}

fn main() {
    Orba::new("Terminal").run(Shell::new);
}
