//! Receive timestamps for the frozen PowerShell paired diagnostic.
//! Launched only by docs/validation/powershell/compare-powershell.py.
use anyhow::{Context, Result, ensure};
use blueberry::probe::Harness;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    sync::mpsc::RecvTimeoutError,
    time::{Duration, Instant},
};

fn until(h: &mut Harness, ms: u64, check: impl Fn(&str) -> bool) -> Result<Option<Instant>> {
    let end = Instant::now() + Duration::from_millis(ms);
    loop {
        if check(&h.viewport_contents()) {
            return Ok(h.last_output_arrival());
        }
        let remaining = end.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Ok(None);
        }
        if let Err(error) = h.pump(remaining) {
            // No bytes before the deadline is expected when draining. A
            // disconnected reader or a transport error invalidates the run.
            if error.downcast_ref::<RecvTimeoutError>() == Some(&RecvTimeoutError::Timeout) {
                return Ok(None);
            }
            return Err(error);
        }
    }
}

fn drain(h: &mut Harness, ms: u64) -> Result<()> {
    until(h, ms, |_| false)?;
    Ok(())
}

fn same(a: &str, b: &str, cmdlet: bool) -> bool {
    if cmdlet {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn selected(row: &str, peer: bool) -> Option<&str> {
    if peer {
        row.split_once('▍')?
            .1
            .trim_start_matches('>')
            .split(['│', '▍'])
            .next()?
            .split_whitespace()
            .next()
    } else {
        row.strip_prefix("│› ")?
            .split('│')
            .next()?
            .split_whitespace()
            .nth(1)
    }
}

fn exact(view: &str, line: &str, cmdlet: bool) -> bool {
    view.lines()
        .filter_map(|s| s.strip_prefix("TARGET> "))
        .any(|s| same(s.trim_end(), line, cmdlet))
}

fn observe(h: &mut Harness, peer: bool, count: usize, case: &[String; 3]) -> Result<Value> {
    let [line, want, suite] = case;
    let cmdlet = suite == "cmdlet";
    let (prefix, _) = line.rsplit_once(' ').context("missing command prefix")?;
    let goal = format!("{prefix} {want}");
    drain(h, 45)?;
    ensure!(
        !exact(&h.viewport_contents(), &goal, cmdlet),
        "stale target at row {count}"
    );
    let input = if peer {
        format!("{line}\t")
    } else {
        line.clone()
    };
    let started = Instant::now();
    h.send(input.as_bytes())?;
    let menu = until(h, 3000, |view| {
        exact(view, line, false)
            && view
                .lines()
                .find_map(|s| selected(s, peer))
                .is_some_and(|name| {
                    if cmdlet {
                        same(
                            name.trim_start_matches('-'),
                            want.trim_start_matches('-'),
                            true,
                        )
                    } else {
                        name == want
                    }
                })
    })?;
    let (fill, confirm) = if menu.is_some() {
        let sent = Instant::now();
        h.send(if peer { b"\r" } else { b"\t" })?;
        let fill = until(h, 1600, |view| exact(view, &goal, cmdlet))?;
        (fill, fill.map(|end| end.duration_since(sent)))
    } else {
        h.send(b"\x1b")?;
        (None, None)
    };
    drain(h, 55)?;
    h.send(b"\x1b[21~")?; // F10 captures and reverts the PSReadLine buffer.
    let deadline = Instant::now() + Duration::from_secs(2);
    let correct = loop {
        if let Ok(text) = fs::read_to_string("lines")
            && text.ends_with('\n')
            && let Some(value) = text.lines().nth(count)
        {
            ensure!(text.lines().count() == count + 1, "extra buffer capture");
            break value
                .trim_start_matches('\u{feff}')
                .strip_prefix('>')
                .is_some_and(|s| same(s.trim_end(), &goal, cmdlet));
        }
        ensure!(
            Instant::now() < deadline,
            "missing buffer capture at row {count}"
        );
        drain(h, 4)?;
    };
    let millis = |d: Duration| d.as_secs_f64() * 1000.0;
    Ok(json!([
        correct,
        menu.map(|a| millis(a.duration_since(started))),
        fill.map(|a| millis(a.duration_since(started))),
        confirm.map(millis)
    ]))
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let shell = args.next().context("missing fixture program")?;
    let peer = env::var("IS_PEER")? == "1";
    let cases: Vec<[String; 3]> = serde_json::from_slice(&fs::read("cases.json")?)?;
    ensure!(
        cases.len() == 57 && cases.first() == cases.get(1),
        "wrong paired fixture"
    );
    ensure!(
        cases
            .iter()
            .flatten()
            .all(|v| v.bytes().all(|c| matches!(c, b' '..=b'~'))),
        "unexpected control input"
    );
    let mut h = Harness::start(
        Path::new(&shell),
        &args.collect::<Vec<_>>(),
        &env::current_dir()?,
        &BTreeMap::new(),
        String::new(),
    )?;
    if !peer {
        h.wait_text("PS ", Duration::from_secs(10))?;
        h.send_text(". .\\init.ps1\r")?;
    }
    h.wait_text("TARGET>", Duration::from_secs(10))?;
    drain(&mut h, 250)?;
    let editor = fs::read_to_string("ok")?;
    let mut rows = Vec::with_capacity(cases.len());
    for (i, case) in cases.iter().enumerate() {
        rows.push(observe(&mut h, peer, i, case)?);
    }
    h.stop()?;
    println!(
        "{}",
        json!({"editor":editor.trim_start_matches('\u{feff}'),"rows":rows})
    );
    Ok(())
}
