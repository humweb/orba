use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use orba_term::{
    CellFlags, CommandSpec, Frame, Geometry, Rgb, Session, SessionConfig, SessionEvent, Vt,
    input::{Key, KeyInput, Mods},
};

const GEOM: Geometry = Geometry { cols: 20, rows: 5, cell_width: 8, cell_height: 16 };

fn snap(vt: &mut Vt) -> Frame {
    let mut f = Frame::default();
    vt.snapshot_into(&mut f).unwrap();
    f
}

#[test]
fn plain_text_and_cursor() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"hello\r\nworld");
    let f = snap(&mut vt);
    assert_eq!((f.cols, f.rows), (20, 5));
    assert!(f.text().starts_with("hello\nworld\n"));
    let c = f.cursor.unwrap();
    assert_eq!((c.x, c.y), (5, 1));
}

#[test]
fn sgr_colors_and_flags() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"\x1b[1;4;38;2;255;128;0mA\x1b[0m\x1b[7mB\x1b[0m");
    let f = snap(&mut vt);
    let a = &f.row(0)[0];
    assert_eq!(a.ch, 'A');
    assert_eq!(a.fg, Rgb::new(255, 128, 0));
    assert!(a.flags.has(CellFlags::BOLD) && a.flags.has(CellFlags::UNDERLINE));
    // Inverse swaps default fg/bg.
    let b = &f.row(0)[1];
    assert_eq!(b.bg, Some(f.foreground));
    assert_eq!(b.fg, f.background);
}

#[test]
fn wide_chars_and_graphemes() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write("日x".as_bytes());
    let f = snap(&mut vt);
    let r = f.row(0);
    assert_eq!(r[0].ch, '日');
    assert!(r[0].flags.has(CellFlags::WIDE));
    assert!(r[1].flags.has(CellFlags::SPACER));
    assert_eq!(r[2].ch, 'x');
}

#[test]
fn dirty_tracking_is_incremental() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"a\r\nb");
    let mut f = Frame::default();
    assert!(vt.snapshot_into(&mut f).unwrap());
    f.clear_dirty();
    assert!(!vt.snapshot_into(&mut f).unwrap(), "clean terminal should not republish");
    vt.write(b"\x1b[3;1Hc");
    assert!(vt.snapshot_into(&mut f).unwrap());
    assert!(f.row_dirty[2]);
    assert!(!f.row_dirty[0]);
}

/// Moving the cursor changes no cells (the render state stays clean), but
/// the new position must still be published.
#[test]
fn cursor_only_moves_republish() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"$ hello");
    let mut f = Frame::default();
    assert!(vt.snapshot_into(&mut f).unwrap());
    f.clear_dirty();
    assert_eq!(f.cursor.map(|c| c.x), Some(7));
    vt.write(b"\x1b[D\x1b[D");
    assert!(vt.snapshot_into(&mut f).unwrap(), "cursor move should republish");
    assert_eq!(f.cursor.map(|c| c.x), Some(5));
    assert!(!vt.snapshot_into(&mut f).unwrap(), "unchanged cursor should not republish");
}

/// The configured cursor applies until a program sets one with DECSCUSR,
/// and comes back when the program resets it (`CSI 0 q`).
#[test]
fn cursor_defaults_and_decscusr() {
    use orba_term::{CursorDefaults, CursorShape};
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.set_cursor_defaults(CursorDefaults { shape: CursorShape::Bar, blink: true }).unwrap();
    let c = snap(&mut vt).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Bar, true));
    vt.write(b"\x1b[2 q"); // steady block
    let c = snap(&mut vt).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Block, false));
    vt.write(b"\x1b[0 q");
    let c = snap(&mut vt).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Bar, true));
    vt.set_cursor_defaults(CursorDefaults { shape: CursorShape::Underline, blink: false }).unwrap();
    let c = snap(&mut vt).cursor.unwrap();
    assert_eq!((c.shape, c.blinking), (CursorShape::Underline, false));
}

#[test]
fn resize_reflows() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"0123456789abcdefghij");
    vt.resize(Geometry { cols: 10, ..GEOM }).unwrap();
    let f = snap(&mut vt);
    assert_eq!(f.cols, 10);
    assert!(f.text().starts_with("0123456789\nabcdefghij\n"));
}

#[test]
fn device_attributes_reply() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    let fx = vt.write(b"\x1b[c");
    assert!(fx.pty_reply.starts_with(b"\x1b[?62"), "{:?}", String::from_utf8_lossy(&fx.pty_reply));
}

#[test]
fn key_encoding_respects_modes() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    let mut out = Vec::new();
    vt.encode_key(&KeyInput::press(Key::ArrowUp, Mods::empty(), None), &mut out).unwrap();
    assert_eq!(out, b"\x1b[A");
    vt.write(b"\x1b[?1h"); // DECCKM
    out.clear();
    vt.encode_key(&KeyInput::press(Key::ArrowUp, Mods::empty(), None), &mut out).unwrap();
    assert_eq!(out, b"\x1bOA");
    out.clear();
    vt.encode_key(&KeyInput::press(Key::C, Mods::CTRL, None), &mut out).unwrap();
    assert_eq!(out, b"\x03");
}

#[test]
fn bracketed_paste() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"\x1b[?2004h");
    let mut out = Vec::new();
    vt.encode_paste("hi", &mut out).unwrap();
    assert_eq!(out, b"\x1b[200~hi\x1b[201~");
}

#[test]
fn session_runs_child_and_exits() {
    let (tx, rx) = mpsc::channel();
    let notify: orba_term::Notify = Arc::new(move |_id, ev| {
        let _ = tx.send(ev);
    });
    let mut cfg = SessionConfig::shell(Geometry { cols: 40, rows: 5, cell_width: 8, cell_height: 16 });
    cfg.command = Some(CommandSpec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "printf 'ready\\033]9;done\\007'; read x; echo got:$x".into()],
    });
    let s = Session::spawn(1, cfg, notify).unwrap();

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut saw_notify = false;
    while !s.frame().text().contains("ready") {
        if let Ok(SessionEvent::Osc(_)) = rx.recv_timeout(Duration::from_millis(50)) {
            saw_notify = true;
        }
        assert!(Instant::now() < deadline, "no output: {}", s.frame().text());
    }
    s.write_raw(b"abc\r".to_vec());
    let mut exited = None;
    while exited.is_none() {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(SessionEvent::Exited(c)) => exited = Some(c),
            Ok(SessionEvent::Osc(_)) => saw_notify = true,
            _ => {}
        }
        assert!(Instant::now() < deadline, "child did not exit: {}", s.frame().text());
    }
    assert!(s.frame().text().contains("got:abc"), "{}", s.frame().text());
    assert!(saw_notify);
    assert_eq!(exited, Some(Some(0)));
}

#[test]
fn drag_selection_and_copy() {
    use orba_term::input::{MouseAction, MouseButton, MouseInput};
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"hello world\r\nsecond");
    let mut out = Vec::new();
    let ev = |action, x: f32, y: f32| MouseInput {
        action,
        button: Some(MouseButton::Left),
        x,
        y,
        mods: Mods::empty(),
        any_pressed: action != MouseAction::Release,
    };
    vt.mouse(&ev(MouseAction::Press, 1.0, 4.0), &mut out).unwrap();
    vt.mouse(&ev(MouseAction::Motion, 4.0 * 8.0 + 7.0, 4.0), &mut out).unwrap();
    vt.mouse(&ev(MouseAction::Release, 4.0 * 8.0 + 7.0, 4.0), &mut out).unwrap();
    assert_eq!(vt.selection_text().as_deref(), Some("hello"));
    let f = snap(&mut vt);
    assert!(f.row(0)[0].flags.has(CellFlags::SELECTED));
    assert!(!f.row(0)[6].flags.has(CellFlags::SELECTED));
    assert!(out.is_empty(), "no mouse reports without tracking");

    // Double-click selects a word.
    vt.mouse(&ev(MouseAction::Press, 7.0 * 8.0, 4.0), &mut out).unwrap();
    vt.mouse(&ev(MouseAction::Release, 7.0 * 8.0, 4.0), &mut out).unwrap();
    vt.mouse(&ev(MouseAction::Press, 7.0 * 8.0, 4.0), &mut out).unwrap();
    vt.mouse(&ev(MouseAction::Release, 7.0 * 8.0, 4.0), &mut out).unwrap();
    assert_eq!(vt.selection_text().as_deref(), Some("world"));
}

#[test]
fn dragging_past_the_top_scrolls_and_extends_the_selection_into_history() {
    use orba_term::input::{MouseAction, MouseButton, MouseInput};
    let mut vt = Vt::new(GEOM, 1000).unwrap();
    for i in 0..60 {
        vt.write(format!("line{i}\r\n").as_bytes());
    }
    vt.write(b"end");
    let mut out = Vec::new();
    let ev = |action, x: f32, y: f32| MouseInput { action, button: Some(MouseButton::Left), x, y, mods: Mods::empty(), any_pressed: action != MouseAction::Release };
    let bottom = (GEOM.rows as u32 * GEOM.cell_height) as f32 - 1.0;
    vt.mouse(&ev(MouseAction::Press, 3.0 * GEOM.cell_width as f32, bottom), &mut out).unwrap();
    assert!(vt.is_selecting());
    // Held at the top row, scrolled up 3 times by 10 lines.
    for _ in 0..3 {
        assert!(vt.drag_scroll(10, &ev(MouseAction::Motion, 0.0, 0.0), &mut out).unwrap());
    }
    vt.mouse(&ev(MouseAction::Release, 0.0, 0.0), &mut out).unwrap();
    let text = vt.selection_text().unwrap();
    let first = text.lines().next().unwrap();
    let last = text.lines().last().unwrap();
    // 30 lines back from the screen's top, down to where the drag started.
    let top_line: usize = first.trim_start_matches("line").parse().unwrap();
    assert!(top_line < 60 - GEOM.rows as usize - 20, "selection starts at {first}");
    assert_eq!(last, "end");
    assert!(text.lines().count() > GEOM.rows as usize + 20, "{text}");

    // Without a selection being made, nothing scrolls.
    assert!(!vt.drag_scroll(10, &ev(MouseAction::Motion, 0.0, 0.0), &mut out).unwrap());
}

#[test]
fn mouse_tracking_reports_and_wheel() {
    use orba_term::input::{MouseAction, MouseButton, MouseInput};
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"\x1b[?1000h\x1b[?1006h"); // normal tracking, SGR format
    let mut out = Vec::new();
    vt.mouse(
        &MouseInput { action: MouseAction::Press, button: Some(MouseButton::Left), x: 17.0, y: 20.0, mods: Mods::empty(), any_pressed: true },
        &mut out,
    )
    .unwrap();
    assert_eq!(out, b"\x1b[<0;3;2M");
    out.clear();
    vt.wheel(1, 0.0, 0.0, Mods::empty(), &mut out).unwrap();
    assert!(out.starts_with(b"\x1b[<64;"), "{:?}", String::from_utf8_lossy(&out));
}

/// `cargo test -p term --release -- --ignored throughput --nocapture`
#[test]
#[ignore]
fn throughput() {
    let (tx, rx) = mpsc::channel();
    let notify: orba_term::Notify = Arc::new(move |_id, ev| {
        if let SessionEvent::Exited(_) = ev {
            let _ = tx.send(());
        }
    });
    // ~48 MB of SGR-colored lines.
    let path = std::env::temp_dir().join("witty-throughput.txt");
    let mut data = String::new();
    for i in 0..600_000 {
        let lorem = "lorem ipsum dolor sit amet consectetur adipiscing elit sed do eiusmod"; let tail = &lorem[..(40 + i % 40).min(lorem.len())];
        data.push_str(&format!("\x1b[3{}mline {i:07}\x1b[0m {tail}\n", i % 8));
    }
    std::fs::write(&path, &data).unwrap();
    let mut cfg = SessionConfig::shell(Geometry { cols: 200, rows: 60, cell_width: 8, cell_height: 16 });
    cfg.command = Some(CommandSpec { program: "/bin/cat".into(), args: vec![path.display().to_string()] });
    let start = Instant::now();
    let s = Session::spawn(1, cfg, notify).unwrap();
    // Consume frames like a renderer would.
    while rx.try_recv().is_err() {
        let _ = s.frame().text().len();
        std::thread::sleep(Duration::from_millis(8));
    }
    let el = start.elapsed();
    let bytes = data.len() as u64;
    println!("throughput: {:.1} MB in {:?} = {:.0} MB/s", bytes as f64 / 1e6, el, bytes as f64 / 1e6 / el.as_secs_f64());
}

fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[test]
fn kitty_graphics_rgba_and_png() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    // 2x2 raw RGBA, transmit + display at the cursor.
    let px: Vec<u8> = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 128]].concat();
    vt.write(format!("ab\x1b_Ga=T,f=32,s=2,v=2,i=7;{}\x1b\\", b64(&px)).as_bytes());
    let f = snap(&mut vt);
    assert_eq!(f.placements.len(), 1, "raw rgba placement");
    let p = f.placements[0];
    assert_eq!((p.x, p.y, p.w, p.h), (16.0, 0.0, 2.0, 2.0));
    let img = &f.images[&p.generation];
    assert_eq!((img.width, img.height), (2, 2));
    assert_eq!(&img.rgba[..], &px[..]);

    // PNG (f=100), placed below text with an explicit cell size.
    let mut png_bytes = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png_bytes, 3, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&[10, 20, 30, 40, 50, 60, 70, 80, 90]).unwrap();
    }
    vt.write(format!("\r\n\x1b_Ga=T,f=100,i=8,c=4,r=2,z=-1;{}\x1b\\", b64(&png_bytes)).as_bytes());
    let mut f2 = Frame::default();
    vt.snapshot_into(&mut f2).unwrap();
    assert_eq!(f2.placements.len(), 2, "{:?}", f2.placements);
    let png_p = f2.placements.iter().find(|p| p.layer == orba_term::ImageLayer::BelowText).expect("png placement");
    assert_eq!((png_p.w, png_p.h), (32.0, 32.0), "4x2 cells at 8x16");
    let png_img = &f2.images[&png_p.generation];
    assert_eq!(&png_img.rgba[..8], &[10, 20, 30, 255, 40, 50, 60, 255]);

    // Deleting all images clears placements.
    vt.write(b"\x1b_Ga=d\x1b\\");
    let mut f3 = Frame::default();
    vt.snapshot_into(&mut f3).unwrap();
    assert!(f3.placements.is_empty());
}

#[test]
fn ime_commit_text_reaches_child() {
    let (tx, rx) = mpsc::channel();
    let notify: orba_term::Notify = Arc::new(move |_id, ev| {
        let _ = tx.send(ev);
    });
    let mut cfg = SessionConfig::shell(Geometry { cols: 40, rows: 5, cell_width: 8, cell_height: 16 });
    cfg.command = Some(CommandSpec { program: "/bin/sh".into(), args: vec!["-c".into(), "read x; printf 'got:%s' \"$x\"".into()] });
    let s = Session::spawn(1, cfg, notify).unwrap();
    // Dead-key result and CJK composition, as committed by the IME.
    s.send_text("é日本".into());
    s.write_raw(b"\r".to_vec());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(SessionEvent::Exited(_)) = rx.recv_timeout(Duration::from_millis(50)) {
            break;
        }
        assert!(Instant::now() < deadline);
    }
    assert!(s.frame().text().contains("got:é日本"), "{}", s.frame().text());
}

/// Reproduces prompt duplication when dragging a split divider, using the
/// user's real zsh config. `cargo test -p term --test vt -- --ignored resize_storm --nocapture`
#[test]
#[ignore]
fn resize_storm_prompt_copies() {
    fn run(integration: bool) -> (usize, String) {
        let (tx, rx) = mpsc::channel();
        let notify: orba_term::Notify = Arc::new(move |_id, ev| {
            let _ = tx.send(ev);
        });
        let mut cfg = SessionConfig::shell(Geometry { cols: 120, rows: 30, cell_width: 8, cell_height: 16 });
        cfg.command = Some(CommandSpec { program: "/bin/zsh".into(), args: vec!["-l".into()] });
        if integration {
            let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shell/zsh");
            cfg.env.push(("ZDOTDIR".into(), dir.into()));
        }
        let s = Session::spawn(1, cfg, notify).unwrap();
        // Let the shell fully start (instant prompt + gitstatus).
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            let _ = rx.recv_timeout(Duration::from_millis(100));
        }
        if std::env::var_os("WITTY_STORM_AFTER_CMD").is_some() {
            s.write_raw(b"echo hello\r".to_vec());
            std::thread::sleep(Duration::from_millis(1500));
        }
        let osc: Vec<String> = rx.try_iter().filter_map(|e| match e { SessionEvent::Osc(o) => Some(format!("{o:?}")), _ => None }).collect();
        println!("osc events before storm: {osc:?}");
        let widths: Vec<u16> = (0..20).map(|i| 120 - i * 4).chain((0..20).map(|i| 44 + i * 4)).collect();
        for chunk in widths.chunks(3) {
            for w in chunk {
                s.resize(Geometry { cols: *w, rows: 30, cell_width: 8, cell_height: 16 });
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        std::thread::sleep(Duration::from_millis(1500));
        let text = s.frame().text();
        let prompts = text.lines().filter(|l| l.contains('❯') || l.trim_end().ends_with('%') || l.trim_end().ends_with('$')).count();
        (prompts, text)
    }
    let (without, t1) = run(false);
    let (with, t2) = run(true);
    println!("--- without integration: {without} prompt lines ---\n{t1}");
    println!("--- with integration: {with} prompt lines ---\n{t2}");
    // One live prompt (plus the earlier `❯ echo hello` line when a command ran first).
    let expected = if std::env::var_os("WITTY_STORM_AFTER_CMD").is_some() { 2 } else { 1 };
    assert_eq!(with, expected, "expected a single clean prompt after resizing");
    assert!(!t2.contains("~ \n") && t2.matches("PM").count() <= expected, "leftover prompt fragments:\n{t2}");
}

#[test]
fn resize_clears_marked_prompt() {
    let mut vt = Vt::new(Geometry { cols: 40, rows: 6, cell_width: 8, cell_height: 16 }, 100).unwrap();
    vt.write(b"output line\r\n");
    // Two-line prompt: path + right-aligned clock, then the input line.
    // redraw=1 is required: libghostty embedders default prompt redraw off.
    vt.write(b"\x1b]133;A;cl=line;redraw=1\x07~/dir                          12:00:00\r\n> \x1b]133;B\x07");
    vt.resize(Geometry { cols: 20, rows: 6, cell_width: 8, cell_height: 16 }).unwrap();
    let f = snap(&mut vt);
    println!("{}", f.text());
    assert!(f.text().contains("output line"));
    assert!(!f.text().contains("12:00"), "prompt rows should be cleared before reflow:\n{}", f.text());
}

#[test]
fn search_rows_match_scrollback() {
    let mut vt = Vt::new(GEOM, 1000).unwrap();
    for i in 0..30 {
        vt.write(format!("line {i}\r\n").as_bytes());
    }
    vt.write(b"0123456789abcdefghijWRAPPED");
    let f = snap(&mut vt);
    let text = vt.screen_text().unwrap();
    // One line per screen row, scrollback included.
    assert_eq!(text.split('\n').count() as u64, f.scrollbar.total);
    let m = orba_term::search::find(&text, "line 2");
    assert_eq!(m.first().map(|m| (m.row, m.col)), Some((2, 0)));
    assert_eq!(m.len(), 11, "line 2, 20..29");
    let w = orba_term::search::find(&text, "WRAPPED");
    assert_eq!(w.first().map(|m| m.row as u64), Some(f.scrollbar.total - 1), "wrapped tail is its own row");
}

#[test]
fn osc8_links_are_flagged_and_resolvable() {
    let mut vt = Vt::new(GEOM, 100).unwrap();
    vt.write(b"see \x1b]8;;https://example.com/x\x1b\\docs\x1b]8;;\x1b\\ ok");
    let f = snap(&mut vt);
    let row = f.row(0);
    let linked: Vec<bool> = row[..10].iter().map(|c| c.flags.has(orba_term::CellFlags::LINK)).collect();
    assert_eq!(linked, [false, false, false, false, true, true, true, true, false, false]);
    assert_eq!(vt.hyperlink_at(5, 0).as_deref(), Some("https://example.com/x"));
    assert_eq!(vt.hyperlink_at(1, 0), None);
}

/// `cargo test -p term --release --test vt -- --ignored search_perf --nocapture`
#[test]
#[ignore]
fn search_perf() {
    let g = Geometry { cols: 142, rows: 54, cell_width: 16, cell_height: 32 };
    let mut vt = Vt::new(g, 20_000).unwrap();
    let mut buf = String::new();
    for i in 0..25_000 {
        buf.push_str(&format!("[{i:>6}] compile witty terminal render agent split error=0x{i:04x} module_{} ok ok\r\n", i % 97));
    }
    vt.write(buf.as_bytes());
    let t = std::time::Instant::now();
    let text = vt.screen_text().unwrap();
    let dump = t.elapsed();
    let kb = text.len() / 1024;
    let t = std::time::Instant::now();
    let mut hay = orba_term::search::Haystack::new(text);
    let index = t.elapsed();
    for q in ["error", "e", "module_42 ok", "nomatchxyz", "Error"] {
        let t = std::time::Instant::now();
        let m = hay.find(q);
        eprintln!("find {q:>14}: {:>7} matches in {:?}", m.len(), t.elapsed());
    }
    eprintln!("dump: {} rows, {kb} KB in {dump:?}; index {index:?}", hay.rows());
}

/// The scrollback setting is in lines; libghostty's limit is bytes, so
/// it must be converted (it once kept ~400 rows for "20000").
#[test]
fn scrollback_keeps_configured_lines() {
    for cols in [80u16, 142, 240] {
        let g = Geometry { cols, rows: 30, cell_width: 16, cell_height: 32 };
        let mut vt = Vt::new(g, 2_000).unwrap();
        let line = "y".repeat(cols as usize - 2);
        let mut buf = String::new();
        for _ in 0..6_000 {
            buf.push_str(&line);
            buf.push_str("\r\n");
        }
        vt.write(buf.as_bytes());
        let f = snap(&mut vt);
        assert!(f.scrollbar.total >= 2_000, "cols {cols}: only {} rows kept", f.scrollbar.total);
        assert!(f.scrollbar.total < 6_000, "cols {cols}: limit not applied");
    }
}

#[test]
#[ignore]
fn scrollback_bytes_per_row() {
    for cols in [80u16, 142, 240] {
        let g = Geometry { cols, rows: 50, cell_width: 16, cell_height: 32 };
        let limit = 50_000_000usize;
        let mut vt = Vt::new(g, limit).unwrap();
        let line = "x".repeat(cols as usize - 2);
        let mut buf = String::new();
        for _ in 0..200_000 {
            buf.push_str(&line);
            buf.push_str("\r\n");
        }
        vt.write(buf.as_bytes());
        let f = { let mut f = Frame::default(); vt.snapshot_into(&mut f).unwrap(); f };
        eprintln!("cols {cols:>3}: {} rows kept -> {} bytes/row", f.scrollbar.total, limit as u64 / f.scrollbar.total);
    }
}

/// A session over a byte stream the test controls, as a remote shell would be.
#[test]
fn an_attached_session_draws_its_stream_sends_input_resizes_and_ends_with_it() {
    use std::sync::Mutex;
    let (events, rx) = mpsc::channel();
    let notify: orba_term::Notify = Arc::new(move |_id, ev| {
        let _ = events.send(ev);
    });
    let (output, reader) = orba_term::output_channel();
    let typed = Arc::new(Mutex::new(Vec::<u8>::new()));
    let sizes = Arc::new(Mutex::new(Vec::<(u16, u16)>::new()));
    let remote = orba_term::Remote {
        output: Box::new(reader),
        input: Box::new(orba_term::InputFn({
            let typed = typed.clone();
            move |bytes: &[u8]| {
                typed.lock().unwrap().extend_from_slice(bytes);
                true
            }
        })),
        resize: Box::new({
            let sizes = sizes.clone();
            move |cols, rows| sizes.lock().unwrap().push((cols, rows))
        }),
        stop: Box::new(|| {}),
        exit_code: Box::new(|| Some(3)),
    };
    let s = Session::attach(7, SessionConfig::shell(Geometry { cols: 40, rows: 5, cell_width: 8, cell_height: 16 }), remote, notify).unwrap();

    assert!(output.send(b"pod $ ".to_vec()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !s.frame().text().contains("pod $") {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        assert!(Instant::now() < deadline, "no output: {}", s.frame().text());
    }
    s.write_raw(b"ls\r".to_vec());
    s.resize(Geometry { cols: 60, rows: 10, cell_width: 8, cell_height: 16 });
    while typed.lock().unwrap().as_slice() != b"ls\r" || sizes.lock().unwrap().is_empty() {
        let _ = rx.recv_timeout(Duration::from_millis(20));
        assert!(Instant::now() < deadline, "input {:?}, sizes {:?}", typed.lock().unwrap(), sizes.lock().unwrap());
    }
    assert_eq!(sizes.lock().unwrap().last(), Some(&(60, 10)));

    // The stream ending is the session ending, with the code the remote gives.
    drop(output);
    let exited = loop {
        if let Ok(SessionEvent::Exited(code)) = rx.recv_timeout(Duration::from_millis(50)) {
            break code;
        }
        assert!(Instant::now() < deadline, "the session did not end");
    };
    assert_eq!(exited, Some(3));
}
