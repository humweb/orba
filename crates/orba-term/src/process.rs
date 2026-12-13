//! Foreground-process inspection for a PTY: which program the user is
//! running in a session's shell right now (e.g. an agent typed at the prompt).

/// A process as seen from outside: enough to recognize an agent and to tell
/// it apart from a later process that reuses its pid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: i32,
    /// Start time (opaque, platform units). `(pid, start)` identifies a process.
    pub start: u64,
    /// Kernel process name (may be a version number for symlinked binaries).
    pub comm: String,
    pub argv: Vec<String>,
    /// `WITTY_AGENT` from the process environment: names the agent behind a
    /// wrapper command (sandbox, VM launcher) the app cannot recognize itself.
    pub agent_hint: Option<String>,
}

impl ProcInfo {
    /// Names to match against agent profiles, most specific first: the
    /// override, argv[0], the script run by an interpreter (`node …/claude`),
    /// and the kernel name.
    pub fn names(&self) -> Vec<String> {
        let base = |s: &str| s.rsplit('/').next().unwrap_or(s).to_string();
        let mut out = Vec::new();
        if let Some(h) = &self.agent_hint {
            out.push(h.clone());
        }
        if let Some(a0) = self.argv.first() {
            let b = base(a0);
            let b = b.trim_start_matches('-').to_string(); // login shells: "-zsh"
            let lower = b.to_ascii_lowercase();
            let interp = matches!(lower.as_str(), "node" | "bun" | "deno" | "ruby" | "uv" | "npx" | "bunx") || lower.starts_with("python");
            out.push(b);
            if interp {
                // First non-flag argument is the script.
                if let Some(script) = self.argv.iter().skip(1).find(|a| !a.starts_with('-')) {
                    let s = base(script);
                    out.push(s.trim_end_matches(".js").trim_end_matches(".mjs").trim_end_matches(".py").to_string());
                    // `node …/node_modules/@openai/codex/bin/codex.js` → "codex"
                    if let Some(pkg) = script.rsplit("node_modules/").next().filter(|_| script.contains("node_modules/")) {
                        let mut seg = pkg.split('/');
                        let first = seg.next().unwrap_or_default();
                        let name = if first.starts_with('@') { seg.next().unwrap_or_default() } else { first };
                        if !name.is_empty() {
                            out.push(name.to_string());
                        }
                    }
                }
            }
        }
        if !self.comm.is_empty() {
            out.push(base(&self.comm));
        }
        out.dedup();
        out
    }
}

/// Foreground process group of the terminal `fd` (its leader's pid).
#[cfg(unix)]
pub fn foreground_pgrp(fd: i32) -> Option<i32> {
    // SAFETY: tcgetpgrp only reads terminal state for a valid fd.
    let pg = unsafe { libc::tcgetpgrp(fd) };
    (pg > 0).then_some(pg)
}

#[cfg(not(unix))]
pub fn foreground_pgrp(_fd: i32) -> Option<i32> {
    None
}

/// Whether `pid` still names the process that started at `start`.
pub fn same_process(pid: i32, start: u64) -> bool {
    start_time(pid).is_some_and(|s| s == start)
}

#[cfg(target_os = "macos")]
pub fn start_time(pid: i32) -> Option<u64> {
    // SAFETY: proc_pidinfo fills at most `size` bytes of the zeroed struct.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        let n = libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size);
        (n == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
    }
}

#[cfg(target_os = "macos")]
fn comm(pid: i32) -> String {
    // SAFETY: as above.
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        if libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut libc::c_void, size) != size {
            return String::new();
        }
        let name = if info.pbi_name[0] != 0 { &info.pbi_name[..] } else { &info.pbi_comm[..] };
        let bytes: Vec<u8> = name.iter().take_while(|c| **c != 0).map(|c| *c as u8).collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// argv and environment via `KERN_PROCARGS2`:
/// `argc:i32, exec_path\0, \0-padding, argv[0]\0 … argv[argc-1]\0, env\0 …`.
#[cfg(target_os = "macos")]
fn args_env(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: libc::size_t = 0;
    // SAFETY: sysctl with a null buffer only reports the needed size.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, std::ptr::null_mut(), &mut size, std::ptr::null_mut(), 0) } != 0 || size < 4 {
        return None;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: buf holds `size` bytes.
    if unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr() as *mut libc::c_void, &mut size, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    buf.truncate(size);
    Some(parse_procargs2(&buf))
}

/// Split a `KERN_PROCARGS2` buffer into (argv, env).
pub fn parse_procargs2(buf: &[u8]) -> (Vec<String>, Vec<String>) {
    if buf.len() < 4 {
        return (vec![], vec![]);
    }
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).max(0) as usize;
    let mut i = 4;
    // Skip exec_path and its NUL padding.
    while i < buf.len() && buf[i] != 0 {
        i += 1;
    }
    while i < buf.len() && buf[i] == 0 {
        i += 1;
    }
    let mut strings = buf[i..].split(|b| *b == 0).map(|s| String::from_utf8_lossy(s).into_owned());
    let argv: Vec<String> = strings.by_ref().take(argc).collect();
    let env: Vec<String> = strings.take_while(|s| !s.is_empty()).collect();
    (argv, env)
}

#[cfg(target_os = "linux")]
pub fn start_time(pid: i32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 22, counted after the parenthesized comm (which may hold spaces).
    stat.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()
}

#[cfg(target_os = "linux")]
fn comm(pid: i32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn args_env(pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    let split = |b: Vec<u8>| b.split(|c| *c == 0).filter(|s| !s.is_empty()).map(|s| String::from_utf8_lossy(s).into_owned()).collect();
    let argv = split(std::fs::read(format!("/proc/{pid}/cmdline")).ok()?);
    let env = std::fs::read(format!("/proc/{pid}/environ")).map(split).unwrap_or_default();
    Some((argv, env))
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
pub fn start_time(_pid: i32) -> Option<u64> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn comm(_pid: i32) -> String {
    String::new()
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn args_env(_pid: i32) -> Option<(Vec<String>, Vec<String>)> {
    None
}

pub fn info(pid: i32) -> Option<ProcInfo> {
    let start = start_time(pid)?;
    let (argv, env) = args_env(pid).unwrap_or_default();
    let agent_hint = env.iter().find_map(|e| e.strip_prefix("WITTY_AGENT=")).filter(|v| !v.is_empty()).map(str::to_owned);
    Some(ProcInfo { pid, start, comm: comm(pid), argv, agent_hint })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procargs2_layout() {
        let mut b = 2i32.to_ne_bytes().to_vec();
        b.extend_from_slice(b"/usr/local/bin/node\0\0\0\0node\0/x/node_modules/@openai/codex/bin/codex.js\0HOME=/h\0WITTY_AGENT=codex\0\0");
        let (argv, env) = parse_procargs2(&b);
        assert_eq!(argv, vec!["node", "/x/node_modules/@openai/codex/bin/codex.js"]);
        assert_eq!(env, vec!["HOME=/h", "WITTY_AGENT=codex"]);
    }

    #[test]
    fn names_see_through_interpreters() {
        let p = |argv: &[&str], comm: &str| ProcInfo { pid: 1, start: 0, comm: comm.into(), argv: argv.iter().map(|s| s.to_string()).collect(), agent_hint: None };
        assert_eq!(p(&["/Users/a/.local/bin/claude", "--resume", "x"], "2.0.31").names(), vec!["claude", "2.0.31"]);
        let n = p(&["node", "/opt/node_modules/@openai/codex/bin/codex.js"], "node").names();
        assert!(n.contains(&"codex".to_string()), "{n:?}");
        let n = p(&["python3", "-m", "aider"], "python3").names();
        assert!(n.contains(&"aider".to_string()), "{n:?}");
        assert_eq!(p(&["-zsh"], "zsh").names(), vec!["zsh"]);
        let n = p(&["/opt/homebrew/…/Python.app/Contents/MacOS/Python", "/x/fake_agent.py"], "Python").names();
        assert!(n.contains(&"fake_agent".to_string()), "{n:?}");
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn inspects_self() {
        let me = info(std::process::id() as i32).expect("own process");
        assert!(!me.argv.is_empty());
        assert!(same_process(me.pid, me.start));
        assert!(!same_process(me.pid, me.start + 1));
    }
}
